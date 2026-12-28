# Font credits and test fixtures

The 21 local SVG and text test fonts match the [resvg fixtures](https://github.com/linebender/resvg/tree/fd5eab930042a85a342d25373c96eefbb44a9831/crates/resvg/tests/fonts). See [SVG regression fixture credits](../../../CREDITS.md#svg-regression-fixtures) for the comparison scope. The names and notices below are taken from the embedded font metadata, the accompanying license files and the linked upstream releases. The [research credits](../../../CREDITS.md) cover rendering and test methods. The original download revision is unknown where no revision is given.

## Color emoji

- `TwitterColorEmoji.subset.ttf` is a Unicode subset of Brad Erickson's [Twemoji Color Font v14.0.2](https://github.com/13rac1/twemoji-color-font/releases/tag/v14.0.2) with [Twemoji artwork](https://github.com/twitter/twemoji/tree/v14.0.2). Copyright 2016–2022 Brad Erickson and Twitter, Inc. The [release notice](https://github.com/13rac1/twemoji-color-font/blob/v14.0.2/LICENSE.md) specifies [Creative Commons Attribution 4.0 International](https://creativecommons.org/licenses/by/4.0/) for the artwork and TTF ([legal text](https://creativecommons.org/licenses/by/4.0/legalcode)). The [MIT notice](TwitterColorEmoji-LICENSE-MIT.txt) concerns the code. The upstream credits also name Joe Loughry and Terence Eden for the 2013 power symbols.
- `NotoColorEmojiCBDT.subset.ttf` and `NotoColorEmojiCOLR.subset.ttf` are Unicode subsets. The COLR fixture also has a changed family name. Copyright 2022 Google Inc. Both embed version 2.042 and revision [7f49a00](https://github.com/googlefonts/noto-emoji/blob/7f49a00d523ae5f94e52fd9f9a39bac9cf65f958/README.md). The [font license at that revision](https://github.com/googlefonts/noto-emoji/blob/7f49a00d523ae5f94e52fd9f9a39bac9cf65f958/fonts/LICENSE) is [SIL OFL 1.1](Noto-LICENSE-OFL.txt). The project distinguishes its font files from its tools and most images. The existing [Apache notice](NotoColorEmojiCBDT-LICENSE_APACHE.txt) is retained here.

## Other fixtures

| Files | Credits | Local notice |
| --- | --- | --- |
| `Amiri-Regular.ttf` | Khaled Hosny, 2010–2016 | [OFL](Amiri-LICENSE-OFL.txt) |
| `CFF-and-SBIX.otf` | Simon Cozens, 2019 | [Apache 2.0](CFF-and-SBIX-LICENSE-APACHE.txt) |
| `MPLUS1p-Regular.ttf` | M+ Project Authors, 2016 | [OFL](MPLUS1p-LICENSE-OFL.txt) |
| `NotoMono-Regular.ttf`, `NotoSans-*.ttf`, `NotoSerif-Regular.ttf` | Google Inc., 2007 and 2015, Monotype Design Team | [OFL](Noto-LICENSE-OFL.txt) |
| `NotoSansDevanagari-Regular.ttf`, `NotoSansMalayalam-Regular.ttf` | Noto Project Authors, 2022, Jelle Bosma of the Monotype Design Team. [Devanagari](https://github.com/notofonts/devanagari) and [Malayalam](https://github.com/notofonts/malayalam) | [OFL text](Noto-LICENSE-OFL.txt) and [Malayalam notice](NotoSansMalayalam-LICENSE-OFL.txt) |
| `NotoZnamennyMusicalNotation-Regular.ttf` | [Noto Project Authors](https://github.com/notofonts/znamenny), 2022 | [OFL](NotoZnamennyMusicalNotation-OFL.txt) |
| `RobotoFlex.subset.ttf` | Roboto Flex Project Authors, 2017. Subset to printable ASCII below. | [OFL](RobotoFlex-LICENSE-OFL.txt) |
| `SedgwickAveDisplay-Regular.ttf` | Sedgwick Ave Project Authors, 2017, Kevin Burke and Pedro Vergani | [OFL](SedgwickAveDisplay-LICENSE-OFL.txt) |
| `SourceSansPro-Regular.ttf` | Adobe Systems Incorporated, Paul D. Hunt | [OFL and reserved name](SourceSansPro-LICENSE-OFL.md) |
| `Yellowtail-Regular.ttf` | Brian J. Bonislawsky, Astigmatic, 2011 | [Apache 2.0](Yellowtail-LICENSE-Apache2.txt) |

## Subsetting

The following commands describe how the resvg contributors [prepared the subsets](https://github.com/linebender/resvg/blob/fd5eab930042a85a342d25373c96eefbb44a9831/crates/resvg/tests/fonts/README.md) with [fontTools](https://fonttools.readthedocs.io/en/latest/subset/). For the original Noto emoji revision, see the pinned source above.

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
4. Go to the `<name>` section and rename all instances of "Noto Color Emoji" to "Noto Color Emoji COLR" (so that
we can distinguish them from CBDT in tests).
5. Run `fonttools ttx -f NotoColorEmojiCOLR.subset.ttx`

Roboto Flex (Variable Font)
1. Download: https://github.com/googlefonts/roboto-flex/raw/main/fonts/RobotoFlex%5BGRAD%2CXOPQ%2CXTRA%2CYOPQ%2CYTAS%2CYTDE%2CYTFI%2CYTLC%2CYTUC%2Copsz%2Cslnt%2Cwdth%2Cwght%5D.ttf
2. Run `pyftsubset RobotoFlex*.ttf --unicodes="U+0020-007E" --layout-features='*' --output-file=RobotoFlex.subset.ttf`
3. Copy OFL license from https://github.com/googlefonts/roboto-flex/blob/main/OFL.txt
