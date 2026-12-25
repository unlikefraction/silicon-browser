#!/usr/bin/env python3
"""Deploy storage for session recordings, and the function which compresses them.

First build ffmpeg for the function (Docker, once per ffmpeg version):
  docker build --platform linux/arm64 --output target/recording-compressor deploy/recording-compressor

With --enable, the API's machine is also told to use it. The API reads that when it next starts.
"""
import argparse
import hashlib
import io
import json
from pathlib import Path
import shlex
import subprocess
import tempfile
import time
import zipfile

here = Path(__file__).parent
parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
parser.add_argument('--stack', default='silicon-browser-recordings')
parser.add_argument('--api-stack', default='silicon-browser-production')
parser.add_argument('--region', default='us-east-1')
parser.add_argument('--encoder', type=Path, default=Path('target/recording-compressor'))
parser.add_argument('--enable', action='store_true')
args = parser.parse_args()


def aws(*arguments):
    return subprocess.check_output(['aws', '--region', args.region, *arguments], text=True)


def outputs(name):
    stack = json.loads(aws('cloudformation', 'describe-stacks', '--stack-name', name))['Stacks'][0]
    return {item['OutputKey']: item['OutputValue'] for item in stack['Outputs']}


def package():
    """The same files always make the same bytes, so an unchanged function is not deployed again."""
    files = {'handler.py': here / 'recording-compressor/handler.py', 'ffmpeg': args.encoder / 'ffmpeg'}
    files |= {f'licenses/{path.name}': path for path in sorted((args.encoder / 'licenses').iterdir())}
    content = io.BytesIO()
    with zipfile.ZipFile(content, 'w', zipfile.ZIP_DEFLATED) as output:
        for name, path in files.items():
            entry = zipfile.ZipInfo(name)
            entry.compress_type = zipfile.ZIP_DEFLATED
            entry.external_attr = (0o100755 if name == 'ffmpeg' else 0o100644) << 16
            output.writestr(entry, path.read_bytes())
    return content.getvalue()


api = outputs(args.api_stack)
role = json.loads(aws(
    'cloudformation', 'describe-stack-resource', '--stack-name', args.api_stack, '--logical-resource-id', 'InstanceRole',
))['StackResourceDetail']['PhysicalResourceId']
content = package()
key = f'recording-compressor/{hashlib.sha256(content).hexdigest()}.zip'
with tempfile.NamedTemporaryFile(suffix='.zip') as file:
    file.write(content)
    file.flush()
    aws('s3', 'cp', file.name, f"s3://{api['ArtifactBucket']}/{key}", '--sse', 'AES256', '--only-show-errors')
print(aws(
    'cloudformation', 'deploy', '--stack-name', args.stack, '--template-file', str(here / 'recordings.json'),
    '--capabilities', 'CAPABILITY_IAM', '--no-fail-on-empty-changeset',
    '--tags', 'Service=silicon-browser', 'Environment=production', '--parameter-overrides',
    f'InstanceRoleName={role}', f"PackageBucket={api['ArtifactBucket']}", f'PackageKey={key}',
).strip())
made = outputs(args.stack)
print(json.dumps(made))
if not args.enable:
    raise SystemExit(0)

settings = (
    f"SB_RECORDINGS_BUCKET={made['Bucket']}\nSB_RECORDINGS_COMPRESSOR={made['Compressor']}\nSB_RECORDINGS_REGION={args.region}\n"
)
target = '/etc/silicon-browser/recordings.env'
commands = ['set -euo pipefail', 'umask 077', f'printf %s {shlex.quote(settings)} > {target}.new', f'mv -f {target}.new {target}']
command_id = json.loads(aws(
    'ssm', 'send-command', '--document-name', 'AWS-RunShellScript', '--instance-ids', api['InstanceId'],
    '--parameters', json.dumps({'commands': commands}), '--comment', 'Tell the API where recordings are stored',
))['Command']['CommandId']
for _ in range(30):
    time.sleep(2)
    result = json.loads(aws('ssm', 'get-command-invocation', '--command-id', command_id, '--instance-id', api['InstanceId']))
    if result['Status'] not in ['Pending', 'InProgress', 'Delayed']:
        print(json.dumps({'enabled': result['Status'] == 'Success', 'stderr': result['StandardErrorContent']}))
        raise SystemExit(0 if result['Status'] == 'Success' else 1)
raise SystemExit('SSM command still running; inspect the command ID before retrying')
