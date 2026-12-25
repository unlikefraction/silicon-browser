# Allo for the website

A cut of the Allo variable font: Latin letters, weights 400 to 700, sizes 14 to 32, roundness 20.
It is 1/8 of the full font. Other scripts fall back to the system font. Ship `allo-OFL.txt` with it, and
use a new file name when you update it.

`allo-latin-v1.woff2` was made from `AlloVariable.woff2` (the `allo-font` package) with FontTools and Brotli:

```python
from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

font = TTFont("AlloVariable.woff2")
options = subset.Options()
options.hinting = False
options.layout_features = ["kern", "liga", "calt", "tnum", "ccmp", "mark"]
cut = subset.Subsetter(options)
cut.populate(unicodes=[*range(0x20, 0x7F), *range(0xA0, 0x180), 0x2BC, 0x2C6, 0x2DC, *range(0x2010, 0x2028),
                       0x2030, 0x2039, 0x203A, 0x20AC, 0x2122, *range(0x2190, 0x2194), 0x2197, 0x2212])
cut.subset(font)
font = instantiateVariableFont(font, {"ROND": 20, "wght": (400, 700), "opsz": (14, 32)})
font.flavor = "woff2"
font.save("allo-latin-v1.woff2")
```
