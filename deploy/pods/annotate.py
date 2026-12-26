#!/usr/bin/env python3
"""Shows a text on the page of a GitHub run: annotate.py error|notice < TEXT. It cuts it to what fits there."""

import sys

text = sys.stdin.buffer.read().decode(errors="replace").strip()
if text:
    print(f"::{sys.argv[1]}::" + text[:1200].replace("%", "%25").replace("\r", "").replace("\n", "%0A"))
