"""Compress one session recording and store it: a copy to watch for a day, and one in the archive.

The API calls this with {source, bucket, ready_key, archive_key}. `source` is a private link, so it is
never logged. A browser recording is mostly still pages. A page which stays the same is kept for one
second, which is enough for AV1 to make its smallest text sharp, and is not stored again until it changes.
"""
import json
import os
import subprocess
import tempfile
import time
import urllib.request
from urllib.parse import urlsplit

FFMPEG = os.environ.get('FFMPEG', os.path.join(os.path.dirname(os.path.abspath(__file__)), 'ffmpeg'))
# The source and the result have to fit on the function's 10 GB disk together.
LARGEST_SOURCE = 4 * 1024 ** 3
FRAMES_PER_SECOND = 4
# A still page is stored again every 30 seconds, so the video never ends much earlier than the session.
FILTER = f'fps={FRAMES_PER_SECOND}:round=near,mpdecimate=hi=768:lo=320:frac=0.02:keep=3:max=120,format=yuv420p'
# Slowest and smallest first: the encoder preset, and the frames a second it manages on this function.
PRESETS = ((4, 5), (6, 12), (8, 30), (10, 60))
# Leave time to download and store the video.
ENCODING_SHARE = 0.7
STORING_SECONDS = 60


class CompressionFailed(Exception):
    pass


def handle(event, context):
    import boto3
    started = time.monotonic()
    deadline = started + context.get_remaining_time_in_millis() / 1000 - STORING_SECONDS
    with tempfile.TemporaryDirectory(dir=os.environ.get('WORK_DIRECTORY', '/tmp')) as work:
        source, target = os.path.join(work, 'source.mp4'), os.path.join(work, 'small.mp4')
        source_bytes = download(event['source'], source)
        preset = compress(source, target, deadline)
        # Losing the video would be worse than storing it as it came.
        video = target if preset is not None and os.path.getsize(target) < source_bytes else source
        storage = boto3.client('s3')
        kind = {'ContentType': 'video/mp4'}
        storage.upload_file(video, event['bucket'], event['ready_key'], ExtraArgs=kind)
        # Last, because the API takes this copy as proof that everything is stored.
        storage.upload_file(video, event['bucket'], event['archive_key'], ExtraArgs={**kind, 'StorageClass': 'DEEP_ARCHIVE'})
        answer = {
            'source_bytes': source_bytes,
            'bytes': os.path.getsize(video),
            'compressed': video == target,
            'preset': preset,
            'seconds': round(time.monotonic() - started, 1),
        }
    print(json.dumps(answer))
    return answer


def download(url, target):
    if urlsplit(url).scheme != 'https':
        raise CompressionFailed('the source must use HTTPS')
    size = 0
    with urllib.request.urlopen(url, timeout=60) as answer, open(target, 'wb') as output:
        while chunk := answer.read(1024 * 1024):
            size += len(chunk)
            if size > LARGEST_SOURCE:
                raise CompressionFailed('the source is too large')
            output.write(chunk)
    if size == 0:
        raise CompressionFailed('the source is empty')
    return size


def compress(source, target, deadline):
    """Make the smallest video there is time for. The preset used, or None when there is no result."""
    try:
        preset = choose_preset(frames(source), deadline - time.monotonic())
        run(encoding(source, target, preset), deadline - time.monotonic())
        return preset
    except (CompressionFailed, OSError) as error:
        print(json.dumps({'not_compressed': str(error)}))
        return None


def frames(source):
    """The most frames the encoder can get. Reads the file without decoding it."""
    report = run([
        FFMPEG, '-nostdin', '-v', 'error', '-nostats', '-progress', 'pipe:1', '-i', source, '-map', '0:v:0',
        '-c', 'copy', '-f', 'mp4', '-movflags', 'frag_keyframe+empty_moov', '-y', os.devnull,
    ], 120)
    last = dict(line.split('=', 1) for line in report.splitlines() if '=' in line)
    try:
        count, seconds = int(last['frame']), int(last['out_time_us']) / 1_000_000
    except (KeyError, ValueError):
        raise CompressionFailed('the video has no length') from None
    return min(count, int(seconds * FRAMES_PER_SECOND) + 1)


def choose_preset(count, seconds):
    for preset, speed in PRESETS:
        if count / speed <= seconds * ENCODING_SHARE:
            return preset
    return PRESETS[-1][0]


def encoding(source, target, preset):
    return [
        FFMPEG, '-nostdin', '-v', 'error', '-i', source, '-map', '0:v:0', '-map_metadata', '-1',
        '-vf', FILTER, '-fps_mode', 'vfr',
        '-c:v', 'libsvtav1', '-preset', str(preset), '-crf', '60', '-g', '600', '-svtav1-params', 'scm=1',
        '-movflags', '+faststart', '-y', target,
    ]


def run(command, seconds):
    try:
        done = subprocess.run(command, capture_output=True, text=True, errors='replace', timeout=max(seconds, 1))
    except subprocess.TimeoutExpired:
        raise CompressionFailed('there was not enough time') from None
    if done.returncode != 0:
        # Only names files of this function, never the private link.
        raise CompressionFailed(f'ffmpeg stopped with {done.returncode}: {done.stderr[-500:]}')
    return done.stdout
