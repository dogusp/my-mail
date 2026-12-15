# Bundled fonts

my-mail bundles its typefaces so that text looks and measures the same on every distribution and
desktop. They are compiled into the binary as Qt resources and loaded at start by `Theme.qml`
(`FontLoader`); the system's fonts are never relied on.

| File here | Upstream file | Family | Version | Source |
| --- | --- | --- | --- | --- |
| `UbuntuSans-Variable.ttf` | `variable/UbuntuSans[wdth,wght].ttf` | Ubuntu Sans | 1.006 | [UbuntuSans-fonts-1.006.zip](https://github.com/canonical/Ubuntu-Sans-fonts/releases/download/v1.006/UbuntuSans-fonts-1.006.zip) |
| `UbuntuSans-Italic-Variable.ttf` | `variable/UbuntuSans-Italic[wdth,wght].ttf` | Ubuntu Sans | 1.006 | same archive |
| `UbuntuSansMono-Variable.ttf` | `fonts/variable/UbuntuSansMono[wght].ttf` | Ubuntu Sans Mono | 1.100 | [Ubuntu-Sans-Mono-fonts-v1.100.zip](https://github.com/canonical/Ubuntu-Sans-Mono-fonts/releases/download/v1.100/Ubuntu-Sans-Mono-fonts-v1.100.zip) |
| `UbuntuSansMono-Italic-Variable.ttf` | `fonts/variable/UbuntuSansMono-Italic[wght].ttf` | Ubuntu Sans Mono | 1.100 | same archive |

Both archives are Canonical's own GitHub releases (https://github.com/canonical/Ubuntu-Sans-fonts,
https://github.com/canonical/Ubuntu-Sans-Mono-fonts), downloaded on 2026-12-15. The files are
unchanged; only renamed, because square brackets are awkward in resource URLs.

SHA-256 of the files as committed:

```
37e90bba45a2a1172d9f6078e45daebaa1b4e537943205cc1309f142a254fe40  UbuntuSans-Variable.ttf
603f7a4b837143b742a8df3ad3ad80164a50e4529f02e3f6aa533b78e209d3df  UbuntuSans-Italic-Variable.ttf
39c9b0668d54941a359619a24cd0a5d40f75e7c8b1f033c825c667d558b09bc9  UbuntuSansMono-Variable.ttf
cc72950f069c2be3677c4b8bac3977b4546ed3d6203db60d0f4b18b5938a678b  UbuntuSansMono-Italic-Variable.ttf
```

## Licence

The fonts are licensed under the **Ubuntu Font Licence, Version 1.0**, reproduced in
[`LICENCE.txt`](LICENCE.txt) (identical in both releases). Copyright 2010, 2011 Canonical Ltd.
The licence allows bundling and redistribution with software under any licence; the fonts themselves
stay under the Ubuntu Font Licence. "Ubuntu" is a trademark of Canonical Ltd.

## Updating

Download the new release archives from the two repositories above, copy the four variable TTFs
under the names in the table, update the versions and checksums here, and run the QML tests
(`tst_Theme.qml` checks that every font file loads).
