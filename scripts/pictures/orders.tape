# The clip at the top of the README. Make it with scripts/pictures.sh orders.
Output docs/images/orders.gif

Set Shell bash
Set FontFamily "DejaVu Sans Mono"
Set FontSize 16
Set Width 1080
Set Height 640
Set Padding 12
Set Framerate 12
Set TypingSpeed 60ms

Type "consolier --deck decks/orders"
Sleep 500ms
Enter
Sleep 1.2s

# Orders are slow, and the worker is not ready.
Enter
Sleep 3.5s
Down
Sleep 400ms
Down
Sleep 1.5s

# Its logs say why.
Type "l"
Sleep 1.2s
Enter
Sleep 3.5s
Escape
Sleep 1s

# Replace it.
Type "x"
Sleep 1.5s
Type "y"
Sleep 4.2s
Escape
Sleep 4s

# Part of the recovery is left out.
Hide
Sleep 30s
Show
Sleep 6s
