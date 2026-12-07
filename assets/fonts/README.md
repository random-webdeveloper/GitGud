# Bundled fonts

| Datei | Schrift | Lizenz | Quelle |
|---|---|---|---|
| `GoogleSansFlex-*.ttf` | Google Sans Flex, statische Schnitte 400–800 | SIL OFL 1.1 – `GoogleSansFlex-OFL.txt` | github.com/google/fonts, `ofl/googlesansflex` |
| `GoogleSansCode-*.ttf` | Google Sans Code, statische Schnitte 400/500/700 | SIL OFL 1.1 – `GoogleSansCode-OFL.txt` | github.com/google/fonts, `ofl/googlesanscode` |

Die OFL-Texte müssen mit den Fonts ausgeliefert werden. „Google“, „Google Sans“
und „Google Sans Flex“ sind Marken von Google LLC (siehe `*-TRADEMARKS.md`):
nicht im Produktnamen von GitGud verwenden, keine Verbindung zu Google andeuten.

Die statischen Schnitte wurden mit `fontTools.varLib.instancer` aus den variablen
Originalen erzeugt (Flex: wdth 100, opsz 12, slnt 0, ROND 0), weil GPUI unter
Linux die wght-Achse variabler Fonts nicht auswertet. Das ist eine unter der OFL
erlaubte Modified Version; die Lizenz enthält keine Reserved Font Names.
