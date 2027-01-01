noido asks before closing when it can't save, and closes once it can

apps: desktop
document: garden.md

highlight "young ones alone"
write note on "young ones alone": "How old is the one by the gate?"
block saving
close window
expect question "Quit anyway?"
answer "Cancel"
expect highlights "young ones alone"
expect note "How old is the one by the gate?" at "young ones alone"
close window
expect question "Quit anyway?"
answer "Cancel"
allow saving
close window
expect closed
open again
expect highlights "young ones alone"
expect note "How old is the one by the gate?" at "young ones alone"
