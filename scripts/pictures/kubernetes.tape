# The picture of the kubernetes deck. Make it with scripts/pictures.sh kubernetes.
# Its cluster is made up: see cluster.py.
Set Shell bash
Set FontFamily "DejaVu Sans Mono"
Set FontSize 16
Set Width 1280
Set Height 640
Set Padding 12

Type "consolier --deck decks/kubernetes"
Enter
Sleep 1.5s
Enter
Sleep 2s
Down
Down
Down
Sleep 1s
Screenshot docs/images/kubernetes.png
Sleep 500ms
