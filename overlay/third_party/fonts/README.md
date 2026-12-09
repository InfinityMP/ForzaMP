# Fonts embedded in infinity-overlay.dll (src/v4/fonts_v4.rc)

| File | Font | Licence | Source |
| --- | --- | --- | --- |
| Nunito-Regular.ttf, Nunito-SemiBold.ttf, Nunito-Bold.ttf, Nunito-ExtraBold.ttf | Nunito (the Infinity launcher's own font, its Assets/Fonts, unmodified) | SIL Open Font License 1.1 (Nunito-LICENSE.txt) | github.com/googlefonts/nunito, as shipped in the Infinity launcher |

Why: Proton prefixes and the Steam Deck have no Segoe fonts (2026-10-19: no icons, the text
in ImGui's default font), and Microsoft's Segoe files are not ours to ship. The overlay always uses
these, embedded as RCDATA, so its look is the same everywhere and the fonts are covered by the
DLL's signature.
