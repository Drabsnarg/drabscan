-- "Uninstall drabscan" in the Applications folder.
set keepThem to "Remove, keep scans"
set deleteThem to "Remove everything"
set choices to "\"" & deleteThem & "\" also deletes the saved scans and the log in your Library folder. Your own files are not affected either way."
set question to "Remove drabscan from this Mac?" & return & return & choices
-- Cancel ends the script here.
set answer to button returned of (display dialog question with title "Uninstall drabscan" buttons {"Cancel", deleteThem, keepThem} default button keepThem cancel button "Cancel" with icon caution)
set remover to POSIX path of (path to resource "uninstall.sh")
do shell script "/bin/sh " & quoted form of remover with administrator privileges
if answer is deleteThem then
	do shell script "/bin/rm -rf \"$HOME/Library/Application Support/drabscan\""
end if
display dialog "drabscan was removed." with title "Uninstall drabscan" buttons {"OK"} default button "OK"
