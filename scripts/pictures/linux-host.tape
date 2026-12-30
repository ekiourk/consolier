# The picture of the linux-host deck. Make it with scripts/pictures.sh linux-host.
# Its machine is made up: see stand-ins.
Set Shell bash
Set FontFamily "DejaVu Sans Mono"
Set FontSize 16
Set Width 1280
Set Height 640
Set Padding 12

Type "consolier --deck decks/linux-host"
Enter
Sleep 1.5s
Type "/"
Sleep 300ms
Type "Units"
Sleep 500ms
Enter
Sleep 2s
Screenshot docs/images/linux-host.png
Sleep 500ms
