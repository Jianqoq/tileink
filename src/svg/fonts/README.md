# SVG test fonts

These fonts are fixtures for the SVG tests. The table records the terms for each
file family, including the rights retained by the font or artwork authors.

| Font files | Source and license |
| --- | --- |
| `Amiri-Regular.ttf` | [Amiri](https://github.com/aliftype/amiri), [OFL-1.1](Amiri-LICENSE-OFL.txt) |
| `CFF-and-SBIX.otf` | [Simon Cozens' test fonts](https://github.com/simoncozens/test-fonts), [Apache-2.0 notice](CFF-and-SBIX-LICENSE-APACHE.txt) and [license](../../../LICENSE-APACHE) |
| `MPLUS1p-Regular.ttf` | [M+ Project](https://mplusfonts.github.io/), [OFL-1.1](MPLUS1p-LICENSE-OFL.txt) |
| `NotoMono-Regular.ttf`, Latin `NotoSans-*.ttf`, and `NotoSerif-Regular.ttf` | [resvg fixture fonts](https://github.com/linebender/resvg-test-suite/tree/d8e064337faf01bc5a9579187a56dbdbe3eacc72/fonts), [OFL-1.1](Noto-LICENSE-OFL.txt). Noto Mono is Copyright 2007 Google Inc. The Noto Sans and Noto Serif faces are Copyright 2015 Google Inc. |
| `NotoSansDevanagari-Regular.ttf` | [Noto Sans Devanagari](https://github.com/notofonts/devanagari), [OFL-1.1](NotoSansDevanagari-LICENSE-OFL.txt) |
| `NotoSansMalayalam-Regular.ttf` | [Noto Sans Malayalam](https://github.com/notofonts/malayalam), [OFL-1.1](NotoSansMalayalam-LICENSE-OFL.txt) |
| `NotoZnamennyMusicalNotation-Regular.ttf` | [Noto Znamenny](https://github.com/notofonts/znamenny), [OFL-1.1](NotoZnamennyMusicalNotation-OFL.txt) |
| `NotoColorEmojiCBDT.subset.ttf` and `NotoColorEmojiCOLR.subset.ttf` | [Noto Emoji 2.042](https://github.com/googlefonts/noto-emoji/blob/7f49a00d523ae5f94e52fd9f9a39bac9cf65f958/README.md), Copyright 2022 Google Inc., [OFL-1.1 for both fonts](NotoColorEmoji-LICENSE-OFL.txt). The [Apache-2.0 text](NotoColorEmojiCBDT-LICENSE_APACHE.txt) covers applicable upstream artwork and tools. |
| `RobotoFlex.subset.ttf` | [Roboto Flex](https://github.com/googlefonts/roboto-flex), [OFL-1.1](RobotoFlex-LICENSE-OFL.txt). The embedded font notice credits the Roboto Flex Project Authors, Copyright 2017. |
| `SedgwickAveDisplay-Regular.ttf` | [Sedgwick Ave](https://github.com/googlefonts/sedgwickave), [OFL-1.1](SedgwickAveDisplay-LICENSE-OFL.txt) |
| `SourceSansPro-Regular.ttf` | [Adobe Source Sans](https://github.com/adobe-fonts/source-sans), [OFL-1.1](SourceSansPro-LICENSE-OFL.md) |
| `TwitterColorEmoji.subset.ttf` | [Twitter Color Emoji v14.0.2](https://github.com/13rac1/twemoji-color-font/releases/tag/v14.0.2), artwork Copyright 2016–2022 Brad Erickson and Twitter, Inc., [CC BY 4.0](TwitterColorEmoji-LICENSE-CC-BY-4.0.txt). See the [upstream attribution](TwitterColorEmoji-UPSTREAM-NOTICE.md) and [MIT notice for the upstream build code](TwitterColorEmoji-LICENSE-MIT.txt). |
| `Yellowtail-Regular.ttf` | [Yellowtail](https://fonts.google.com/specimen/Yellowtail), [Apache-2.0](Yellowtail-LICENSE-Apache2.txt) |

## Subset changes

Twitter Color Emoji
1. Download: https://github.com/13rac1/twemoji-color-font/releases/download/v14.0.2/TwitterColorEmoji-SVGinOT-14.0.2.zip
2. Run `fonttools subset TwitterColorEmoji-SVGinOT.ttf --unicodes="U+1F601,U+1F980,U+1F3F3,U+FE0F,U+200D,U+1F308,U+1F600,U+1F603,U+1F90C,U+1F90F" --output-file=TwitterColorEmoji.subset.ttf`

Noto Color Emoji (CBDT)
1. Download: https://github.com/googlefonts/noto-emoji/blob/main/fonts/NotoColorEmoji.ttf
2. Run `fonttools subset NotoColorEmoji.ttf --unicodes="U+1F600" --output-file=NotoColorEmojiCBDT.subset.ttf`

Noto COLOR Emoji (COLRv1)
1. Download: https://fonts.google.com/noto/specimen/Noto+Color+Emoji
2. Run `fonttools subset NotoColorEmoji-Regular.ttf --unicodes="U+1F436,U+1F41D,U+1F313,U+1F973" --output-file=NotoColorEmojiCOLR.subset.ttf`
3. Run `fonttools ttx NotoColorEmojiCOLR.subset.ttf`
4. Go to the <name> section and rename all instances of "Noto Color Emoji" to "Noto Color Emoji COLR" (so that
we can distinguish them from CBDT in tests).
5. Run `fonttools ttx -f NotoColorEmojiCOLR.subset.ttx`

Roboto Flex (Variable Font)
1. Download: https://github.com/googlefonts/roboto-flex/raw/main/fonts/RobotoFlex%5BGRAD%2CXOPQ%2CXTRA%2CYOPQ%2CYTAS%2CYTDE%2CYTFI%2CYTLC%2CYTUC%2Copsz%2Cslnt%2Cwdth%2Cwght%5D.ttf
2. Run `pyftsubset RobotoFlex*.ttf --unicodes="U+0020-007E" --layout-features='*' --output-file=RobotoFlex.subset.ttf`
3. Copy OFL license from https://github.com/googlefonts/roboto-flex/blob/main/OFL.txt
