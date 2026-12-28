# Omniput logo

A key with a mouse pointer leaving it: this computer's keyboard and mouse,
going to another computer.

| File | Use |
|---|---|
| `omniput-icon.svg` | app icon, 48 px and up |
| `omniput-icon-small.svg` | the same mark simplified for 16 to 32 px |
| `omniput-logo.svg`, `omniput-logo-dark.svg` | icon and wordmark, for light and dark backgrounds |
| `omniput.ico` | Windows icon (16, 24, 32, 48, 64, 256 px) |
| `png/` | exported sizes |

Colors: blue `#3D6BF5` to navy `#1B2C86` (gradient), pointer mint `#5EEAD4`,
light blue `#8FB0FF` for "put" on dark backgrounds.

Wordmark: Noto Sans Bold (SIL Open Font License), converted to outlines, so
no font is needed to show it.

To re-export the PNGs and the ICO (needs Inkscape and ImageMagick):

    cd assets/logo
    for s in 16 24 32; do inkscape omniput-icon-small.svg -w $s -h $s -o png/omniput-$s.png; done
    for s in 48 64 128 256 512; do inkscape omniput-icon.svg -w $s -h $s -o png/omniput-$s.png; done
    magick png/omniput-{16,24,32,48,64,256}.png omniput.ico
