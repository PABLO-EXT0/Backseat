# Takes the Backseat relay off a server again. Run as root: `sh remove.sh DIR`.
dir=$1
export LC_ALL=C
PATH=$PATH:/usr/sbin:/sbin
exec </dev/null
trap 'rm -rf "$dir"' EXIT

etc=/etc/backseat-relay
port=$(cat $etc/port 2>/dev/null)
wall=$(cat $etc/firewall 2>/dev/null)
systemctl disable --now backseat-relay.service >/dev/null 2>&1
if [ -n "$port" ]; then
  case $wall in
    ufw) ufw delete allow "$port/tcp" >/dev/null 2>&1 ;;
    firewalld)
      firewall-cmd --permanent --remove-port="$port/tcp" >/dev/null 2>&1
      firewall-cmd --remove-port="$port/tcp" >/dev/null 2>&1 ;;
  esac
fi
rm -rf $etc /etc/systemd/system/backseat-relay.service /usr/local/bin/backseat-relay || { echo "fail files"; exit 1; }
systemctl daemon-reload >/dev/null 2>&1
userdel backseat-relay >/dev/null 2>&1
echo done
