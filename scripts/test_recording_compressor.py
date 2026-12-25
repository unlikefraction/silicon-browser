#!/usr/bin/env python3
"""The recording compressor, with a stand-in for S3. Real videos are used when ffmpeg can make them."""
import importlib.util
import io
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import types
import unittest
from contextlib import redirect_stdout
from unittest import mock

SOURCE = pathlib.Path(__file__).resolve().parent.parent / 'deploy/recording-compressor/handler.py'
spec = importlib.util.spec_from_file_location('recording_compressor', SOURCE)
handler = importlib.util.module_from_spec(spec)
spec.loader.exec_module(handler)

FFMPEG = shutil.which('ffmpeg')
ENCODERS = subprocess.run([FFMPEG, '-hide_banner', '-encoders'], capture_output=True, text=True).stdout if FFMPEG else ''
CAN_ENCODE = 'libsvtav1' in ENCODERS and 'libx264' in ENCODERS
LINK = 'https://provider.example/video.mp4?signature=private'
EVENT = {'source': LINK, 'bucket': 'videos', 'ready_key': 'recordings/ready/s.mp4', 'archive_key': 'recordings/archive/s.mp4'}


class Compressor(unittest.TestCase):
    def setUp(self):
        self.folder = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(mock.patch.dict(os.environ, {'WORK_DIRECTORY': str(self.folder)}))
        self.stored = []

    def store(self, video, failing=None, **changes):
        def upload_file(path, bucket, key, ExtraArgs):
            if failing == key:
                raise ConnectionError('storage is away')
            self.stored.append((bucket, key, ExtraArgs.get('StorageClass'), ExtraArgs['ContentType'], pathlib.Path(path).read_bytes()))
        boto3 = types.SimpleNamespace(client=lambda name: types.SimpleNamespace(upload_file=upload_file))
        context = types.SimpleNamespace(get_remaining_time_in_millis=lambda: 900_000)
        output = io.StringIO()
        with mock.patch.dict(sys.modules, {'boto3': boto3}), redirect_stdout(output), \
                mock.patch.object(handler.urllib.request, 'urlopen', lambda url, timeout: io.BytesIO(video)):
            try:
                return handler.handle({**EVENT, **changes}, context)
            finally:
                self.logged = output.getvalue()
                self.assertNotIn('signature', self.logged)
                self.assertEqual(list(self.folder.iterdir()), [], 'nothing is left on the disk')

    def test_a_video_that_cannot_be_compressed_is_stored_as_it_came(self):
        with mock.patch.object(handler, 'FFMPEG', '/nowhere/ffmpeg'):
            answer = self.store(b'not a video')
        self.assertFalse(answer['compressed'])
        self.assertEqual((answer['source_bytes'], answer['bytes']), (11, 11))
        self.assertIn('not_compressed', self.logged)
        self.assertEqual([(bucket, key, kind) for bucket, key, kind, _, _ in self.stored], [
            ('videos', EVENT['ready_key'], None), ('videos', EVENT['archive_key'], 'DEEP_ARCHIVE')])
        self.assertEqual({(kind, content) for *_, kind, content in self.stored}, {('video/mp4', b'not a video')})

    def test_a_larger_result_is_never_stored(self):
        def larger(source, target, deadline):
            pathlib.Path(target).write_bytes(b'x' * 50)
            return 4
        with mock.patch.object(handler, 'compress', larger):
            self.assertFalse(self.store(b'small')['compressed'])
        self.assertEqual(self.stored[1][-1], b'small')

    def test_the_archive_copy_is_never_stored_without_the_other(self):
        with mock.patch.object(handler, 'FFMPEG', '/nowhere/ffmpeg'), self.assertRaises(ConnectionError):
            self.store(b'video', failing=EVENT['ready_key'])
        self.assertEqual(self.stored, [])

    def test_only_a_whole_video_over_https_is_accepted(self):
        for changes, video in (({'source': 'http://provider.example/a'}, b'v'), ({'source': 'file:///etc/passwd'}, b'v'), ({}, b'')):
            with self.assertRaises(handler.CompressionFailed):
                self.store(video, **changes)
        with mock.patch.object(handler, 'LARGEST_SOURCE', 3), self.assertRaises(handler.CompressionFailed):
            self.store(b'more')
        self.assertEqual(self.stored, [])

    def test_a_longer_video_gets_a_faster_preset(self):
        presets = [handler.choose_preset(count, 800) for count in (0, 1_000, 5_000, 12_000, 10_000_000)]
        self.assertEqual(presets, sorted(presets))
        self.assertEqual((presets[0], presets[-1]), (handler.PRESETS[0][0], handler.PRESETS[-1][0]))

    @unittest.skipUnless(CAN_ENCODE, 'needs an ffmpeg with x264 and SVT-AV1')
    def test_a_still_page_takes_almost_no_space_and_keeps_its_length(self):
        # A page which changes once in a minute, with a clock's worth of noise only while it changes.
        original = self.folder.parent / f'original-{os.getpid()}.mp4'
        self.addCleanup(original.unlink)
        subprocess.run([
            FFMPEG, '-v', 'error', '-y', '-f', 'lavfi', '-i', 'testsrc2=size=640x360:rate=10:duration=2,loop=290:1:19,setpts=N/10/TB',
            '-c:v', 'libx264', '-preset', 'ultrafast', '-crf', '18', '-pix_fmt', 'yuv420p', str(original),
        ], check=True)
        with mock.patch.object(handler, 'FFMPEG', FFMPEG), mock.patch.object(handler, 'PRESETS', ((10, 1_000),)):
            most = handler.frames(str(original))
            answer = self.store(original.read_bytes())
        self.assertTrue(answer['compressed'], self.logged)
        self.assertLess(answer['bytes'], answer['source_bytes'] / 4)
        result = self.folder / 'result.mp4'
        result.write_bytes(self.stored[1][-1])
        with mock.patch.object(handler, 'FFMPEG', FFMPEG):
            kept = handler.frames(str(result))
        described = subprocess.run([FFMPEG, '-hide_banner', '-i', str(result)], capture_output=True, text=True).stderr
        self.assertIn('Video: av1', described)
        self.assertIn('640x360', described)
        self.assertGreater(most, 110)
        self.assertLess(kept, 20)


if __name__ == '__main__':
    unittest.main()
