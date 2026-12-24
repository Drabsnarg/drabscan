#!/bin/sh
# Removes what the Mac installer put in place. Runs as an administrator, from
# "Uninstall drabscan". Saved scans are not touched here.
/usr/bin/pkill -x drabscan-window
/bin/rm -rf "/Applications/drabscan.app" "/Applications/Uninstall drabscan.app"
/bin/rm -f /usr/local/bin/drabscan
/usr/sbin/pkgutil --forget io.github.drabsnarg.drabscan > /dev/null 2>&1
exit 0
