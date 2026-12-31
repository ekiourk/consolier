# The picture of the cloudflare deck. Make it with scripts/pictures.sh cloudflare.
# Its website is made up: see stand-ins.
Set Shell bash
Set FontFamily "DejaVu Sans Mono"
Set FontSize 16
Set Width 1280
Set Height 640
Set Padding 12

Type "consolier --deck decks/cloudflare"
Enter
Sleep 1.5s
Enter
Sleep 2s
Screenshot docs/images/cloudflare.png
Sleep 500ms
