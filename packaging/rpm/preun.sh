# Before the package is removed (not upgraded): stop and remove the service,
# tray launchers and Bluetooth change that "omniput install" and "setup"
# added. Pairings in /var/lib/omniput are kept.
if [ "$1" -eq 0 ] && [ -x /usr/bin/omniput ]; then
    /usr/bin/omniput uninstall || true
    /usr/bin/omniput undo || true
fi
