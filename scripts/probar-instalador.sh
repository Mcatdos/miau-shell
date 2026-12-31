#!/usr/bin/env bash
# En un Arch limpio con KWin: instala, repara y quita de verdad (con systemd y KWin inventados).
set -x
pacman -Syu --noconfirm --needed kwin sudo kconfig >/dev/null 2>&1; pacman -Q gtk4 gtk4-layer-shell gcc gpu-screen-recorder qt6-tools
useradd -m miau; echo 'miau ALL=(ALL) NOPASSWD: ALL' >/etc/sudoers.d/miau
mkdir -p /opt/stub; chmod 755 /opt/stub
printf '#!/bin/bash\necho "PKEXEC" >>/tmp/pkexec.log; exec sudo -- "$@"\n' >/opt/stub/pkexec
cat >/opt/stub/systemctl <<'X'
#!/bin/bash
echo "$*" >>/tmp/systemctl.log
case "$*" in
  *is-enabled*plasma-plasmashell*) grep -q "mask --now plasma" /tmp/systemctl.log && ! grep -q "unmask" /tmp/systemctl.log && echo masked;;
  *is-enabled*miau-shell*) grep -q "enable miau-shell" /tmp/systemctl.log;;
  *is-active*) exit 1;;
esac
X
chmod 755 /opt/stub/*; touch /tmp/pkexec.log /tmp/systemctl.log; chmod 666 /tmp/*.log
cp miau-instalador/miau-instalador /opt/; chmod 755 /opt/miau-instalador; cp miau-shell-linux-x86_64/*.tar.gz /opt/p.tar.gz; chmod 644 /opt/p.tar.gz
yo() { sudo -u miau env HOME=/home/miau LANG=C.UTF-8 PATH=/opt/stub:/usr/bin MIAU_PAQUETE=/opt/p.tar.gz "$@"; }
yo /opt/miau-instalador --sustituir; echo "código $?"
echo "contraseñas: $(wc -l </tmp/pkexec.log)"; cat /tmp/systemctl.log
yo find /home/miau -type f -o -type l | grep -v kwin-miau-glass/ ; ls /usr/lib/qt6/plugins/kwin/effects/plugins | grep miau; cat /home/miau/.config/mimeapps.list /home/miau/.config/kwinrc
pacman -Q gtk4-layer-shell gcc gpu-screen-recorder tesseract-data-spa zbar pacman-contrib
echo "=== otra vez"; yo /opt/miau-instalador --terminal </dev/null; yo env PATH=/opt/stub:/usr/bin bash -c 'script -qec "/opt/miau-instalador --terminal" /dev/null <<< 1'; echo "contraseñas: $(wc -l </tmp/pkexec.log)"
echo "=== quitar"; yo /opt/miau-instalador --quitar; echo "código $?"; yo find /home/miau -type f -o -type l; ls /usr/lib/qt6/plugins/kwin/effects/plugins | grep miau; ls /etc/pacman.d/hooks /usr/share/miau-shell; tail -8 /tmp/systemctl.log
