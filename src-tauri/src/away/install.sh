# Puts the Backseat relay on a server. The app copies this there and runs it as
# root: `sh install.sh DIR`, where DIR holds the program (relay) and its key.
# The last lines it prints are read by the app: `port N`, or `fail WHY`.
dir=$1
export LC_ALL=C
PATH=$PATH:/usr/sbin:/sbin
exec </dev/null

fail() { echo "fail $1"; exit 1; }
etc=/etc/backseat-relay
unit=/etc/systemd/system/backseat-relay.service
program=/usr/local/bin/backseat-relay

# Whether something listens on port $1.
busy() {
  hex=$(printf '%04X' "$1")
  cat /proc/net/tcp /proc/net/tcp6 2>/dev/null |
    awk -v end=":$hex" '$4 == "0A" && substr($2, length($2) - 4) == end { found = 1 } END { exit !found }'
}

close_port() {
  case $1 in
    ufw) ufw delete allow "$2/tcp" >/dev/null 2>&1 ;;
    firewalld)
      firewall-cmd --permanent --remove-port="$2/tcp" >/dev/null 2>&1
      firewall-cmd --remove-port="$2/tcp" >/dev/null 2>&1 ;;
  esac
}

old=$(cat $etc/port 2>/dev/null)
old_wall=$(cat $etc/firewall 2>/dev/null)

# Until the new relay runs, any way out puts back what was here before.
files="$etc/key $etc/port $etc/firewall $unit $program"
save= changing= port= wall=none
restore() {
  systemctl stop backseat-relay.service
  [ -n "$was_enabled" ] || systemctl disable backseat-relay.service
  i=0
  for f in $files; do
    i=$((i + 1))
    rm -f "$f"
    if [ -e "$save/$i" ]; then cp -p "$save/$i" "$f"; fi
  done
  if [ -n "$port" ] && [ "$port" != "$old" ]; then close_port "$wall" "$port"; fi
  systemctl daemon-reload
  systemctl reset-failed backseat-relay.service
  [ -z "$was_enabled" ] || systemctl enable backseat-relay.service
  [ -n "$was_running" ] || return 0
  systemctl restart backseat-relay.service
  # Listening again before the app hears that it failed.
  for try in 1 2 3 4 5 6 7 8 9 10; do
    if busy "$old"; then break; fi
    sleep 1
  done
}
finish() {
  [ -z "$changing" ] || restore >/dev/null 2>&1
  rm -rf "$dir" $save
}
trap finish EXIT
trap 'exit 1' HUP INT TERM
# A lost connection shows as a failed write, not as a kill.
trap '' PIPE

save=$(mktemp -d /tmp/backseat-old.XXXXXXXXXX) || fail files
i=0
for f in $files; do
  i=$((i + 1))
  if [ -e "$f" ]; then cp -p "$f" "$save/$i" || fail files; fi
done
was_running= was_enabled=
if systemctl is-active --quiet backseat-relay.service; then was_running=1; fi
if systemctl is-enabled --quiet backseat-relay.service 2>/dev/null; then was_enabled=1; fi
changing=1
systemctl stop backseat-relay.service >/dev/null 2>&1

# The port it had before if it can, so that phones need not learn a new one.
for p in $old 47811 47812 47813 47814 47815 47816 47817 47818 47819 47820; do
  if ! busy "$p"; then port=$p; break; fi
done
[ -n "$port" ] || fail ports

id backseat-relay >/dev/null 2>&1 ||
  useradd --system --user-group --no-create-home --shell /usr/sbin/nologin backseat-relay >/dev/null 2>&1 ||
  fail user

mkdir -p $etc && chmod 755 $etc || fail files
# Readable by the service and nobody else (root aside).
rm -f $etc/key
install -m 0400 -o backseat-relay -g "$(id -gn backseat-relay)" "$dir/key" $etc/key || fail files
# Removed first: a running program cannot be written over.
rm -f $program
cp "$dir/relay" $program && chmod 755 $program || fail files
echo "$port" >$etc/port || fail files

cat >$unit <<UNIT || fail files
[Unit]
Description=Backseat relay: lets a paired phone reach its laptop from away
After=network-online.target
Wants=network-online.target

[Service]
ExecStart=$program --port $port --key-file $etc/key
User=backseat-relay
Restart=always
RestartSec=3
NoNewPrivileges=yes
CapabilityBoundingSet=
AmbientCapabilities=
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectClock=yes
ProtectHostname=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectControlGroups=yes
ProtectProc=invisible
ProcSubset=pid
RestrictAddressFamilies=AF_INET AF_INET6
RestrictNamespaces=yes
RestrictRealtime=yes
RestrictSUIDSGID=yes
LockPersonality=yes
MemoryDenyWriteExecute=yes
SystemCallArchitectures=native
SystemCallFilter=@system-service
SystemCallFilter=~@privileged @resources
UMask=0077
MemoryMax=128M
TasksMax=64
LimitNOFILE=1024

[Install]
WantedBy=multi-user.target
UNIT
chmod 644 $unit

if command -v ufw >/dev/null 2>&1 && ufw status 2>/dev/null | grep -q '^Status: active'; then
  wall=ufw
  ufw allow "$port/tcp" comment 'Backseat relay' >/dev/null || fail firewall
elif command -v firewall-cmd >/dev/null 2>&1 && firewall-cmd --state >/dev/null 2>&1; then
  wall=firewalld
  firewall-cmd --permanent --add-port="$port/tcp" >/dev/null &&
    firewall-cmd --add-port="$port/tcp" >/dev/null || fail firewall
fi
echo $wall >$etc/firewall

systemctl daemon-reload || fail start
systemctl enable backseat-relay.service >/dev/null 2>&1 || fail start
systemctl restart backseat-relay.service || fail start
for try in 1 2 3 4 5 6 7 8 9 10; do
  sleep 1
  if systemctl is-active --quiet backseat-relay.service && busy "$port"; then
    echo "port $port" || exit 1
    changing=
    [ -n "$old" ] && [ "$old" != "$port" ] && close_port "$old_wall" "$old"
    exit 0
  fi
done
fail start
