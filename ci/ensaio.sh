#!/usr/bin/env bash
# Sondagem descartável do runner. Termina sempre com erro para o resto do CI não rodar.
set -uo pipefail

say() { echo; echo "##### $* [$(date +%H:%M:%S)]"; }

say maquina
uname -r; nproc; free -m | head -2; id
ls -l /dev/dri /dev/udmabuf /dev/kvm 2>&1
modinfo -F filename vgem vkms udmabuf 2>&1
ls /lib/modules/"$(uname -r)"/kernel/drivers/gpu/drm 2>&1 | head -60
apt-cache policy linux-modules-extra-"$(uname -r)" 2>/dev/null | head -4

say instalar
sudo apt-get update -qq
t=$SECONDS
sudo apt-get install -y -qq --no-install-recommends \
  libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev >/dev/null 2>&1; echo "dev $? $((SECONDS-t)) s"
t=$SECONDS
sudo apt-get install -y -qq --no-install-recommends \
  gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly \
  gstreamer1.0-libav gstreamer1.0-pipewire gstreamer1.0-tools >/dev/null 2>&1; echo "gst $? $((SECONDS-t)) s"
t=$SECONDS
sudo apt-get install -y -qq --no-install-recommends \
  pipewire pipewire-bin wireplumber xdg-desktop-portal-wlr xdg-desktop-portal sway dbus-daemon python3-gi \
  gir1.2-gstreamer-1.0 gir1.2-gst-plugins-base-1.0 gir1.2-glib-2.0 >/dev/null 2>&1; echo "sessao $? $((SECONDS-t)) s"
for p in gnome-shell xdg-desktop-portal-gnome mutter-common libmutter-18-dev libpipewire-0.3-dev clang libclang-dev; do
  printf '%s: ' "$p"; apt-get install -s --no-install-recommends "$p" 2>/dev/null | grep -c '^Inst'
  apt-get install --no-install-recommends --assume-no "$p" 2>/dev/null | grep -i 'disk space\|download size\|Space needed'
done
dpkg -l | grep -E 'gstreamer|libx264|openh264|libav(codec|util)|pipewire|wireplumber|sway|wlr|xdg-desktop' | awk '{print $2,$3}'
which gcc clang cc pkg-config; pkg-config --modversion gstreamer-1.0 gstreamer-video-1.0 gstreamer-app-1.0

say elementos
time gst-inspect-1.0 >/dev/null 2>&1
time gst-inspect-1.0 >/dev/null 2>&1
for e in x264enc openh264enc vah264enc vah264lpenc vapostproc nvh264enc vp8enc avdec_h264 openh264dec vah264dec \
  nvh264dec vp8dec pipewiresrc pipewiresink videoconvertscale h264parse waylandsink avdec_vp8; do
  if gst-inspect-1.0 --exists "$e"; then echo "tem $e"; else echo "sem $e"; fi
done
gst-inspect-1.0 videoconvertscale | grep -A6 -E 'n-threads|method|matrix-mode|primaries-mode|chroma-mode' | head -60
gst-inspect-1.0 avdec_h264 | grep -A4 -E 'max-threads|output-corrupt|thread-type|min-force|qos|std-compliance|direct-rendering|lowres' | head -60
gst-inspect-1.0 vp8enc | grep -A3 -E 'deadline|cpu-used|end-usage|target-bitrate|keyframe-m|lag-in|threads|buffer-|error-res|undershoot|overshoot|dropframe|token|static-t|max-intra' | head -90

say velocidade
for f in "x264enc tune=zerolatency speed-preset=superfast bitrate=8000 key-int-max=100000 bframes=0" \
  "x264enc tune=zerolatency speed-preset=veryfast bitrate=8000 key-int-max=100000 bframes=0" \
  "x264enc tune=zerolatency speed-preset=ultrafast bitrate=8000 key-int-max=100000 bframes=0" \
  "openh264enc bitrate=8000000 complexity=low usage-type=screen rate-control=bitrate gop-size=100000" \
  "openh264enc bitrate=8000000 complexity=low rate-control=bitrate gop-size=100000 multi-thread=4" \
  "vp8enc deadline=1 cpu-used=8 threads=4 end-usage=cbr target-bitrate=8000000 keyframe-max-dist=100000"; do
  echo "--- $f"
  timeout 90 gst-launch-1.0 -q videotestsrc num-buffers=300 pattern=smpte ! \
    video/x-raw,format=I420,width=1920,height=1080,framerate=60/1 ! queue max-size-buffers=2 ! $f ! fakesink sync=false 2>&1 | tail -2
  s=$(date +%s%N); timeout 90 gst-launch-1.0 -q videotestsrc num-buffers=300 pattern=smpte ! \
    video/x-raw,format=I420,width=1920,height=1080,framerate=60/1 ! $f ! fakesink sync=false >/dev/null 2>&1
  e=$(date +%s%N); echo "$(( (e-s)/300000 )) us por quadro, com a origem"
done
for n in 1 2 4; do for m in bilinear nearest-neighbour; do
  s=$(date +%s%N); gst-launch-1.0 -q videotestsrc num-buffers=300 pattern=smpte ! \
    video/x-raw,format=BGRx,width=1920,height=1080,framerate=60/1 ! \
    videoconvertscale n-threads=$n method=$m ! video/x-raw,format=NV12,colorimetry=bt709 ! fakesink sync=false >/dev/null 2>&1
  e=$(date +%s%N); echo "BGRx para NV12, $n threads, $m: $(( (e-s)/300000 )) us com a origem"
done; done
s=$(date +%s%N); gst-launch-1.0 -q videotestsrc num-buffers=300 pattern=smpte ! \
  video/x-raw,format=BGRx,width=1920,height=1080,framerate=60/1 ! fakesink sync=false >/dev/null 2>&1
e=$(date +%s%N); echo "so a origem BGRx: $(( (e-s)/300000 )) us"

say portal
R=$(mktemp -d); mkdir -p "$R"/{run,config/sway,config/xdg-desktop-portal,config/xdg-desktop-portal-wlr,home}; chmod 700 "$R/run"
cat >"$R/config/sway/config" <<'CFG'
output HEADLESS-1 resolution 1280x720 position 0,0 scale 1
default_border none
CFG
printf '[preferred]\ndefault=wlr\n' >"$R/config/xdg-desktop-portal/portals.conf"
printf '[screencast]\nchooser_type=simple\nchooser_cmd=echo HEADLESS-1\n' >"$R/config/xdg-desktop-portal-wlr/config"
cat >"$R/portal.py" <<'PY'
import sys, time, os
import gi
gi.require_version("Gst", "1.0"); gi.require_version("GstApp", "1.0")
from gi.repository import Gio, GLib, Gst, GstApp
Gst.init(None)
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
me = bus.get_unique_name()[1:].replace(".", "_")
loop = GLib.MainLoop()
P, O = "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop"
SC = "org.freedesktop.portal.ScreenCast"
count = 0
def request(method, sig, *args, **options):
    global count
    count += 1
    token = f"t{count}"
    path = f"/org/freedesktop/portal/desktop/request/{me}/{token}"
    result = []
    def heard(c, s, o, i, m, p):
        result.append(p.unpack()); loop.quit()
    sub = bus.signal_subscribe(P, "org.freedesktop.portal.Request", "Response", path, None, 0, heard)
    options["handle_token"] = GLib.Variant("s", token)
    bus.call_sync(P, O, SC, method, GLib.Variant(sig, (*args, options)), None, 0, 20000)
    GLib.timeout_add_seconds(20, loop.quit)
    loop.run()
    bus.signal_unsubscribe(sub)
    print(method, result, flush=True)
    return result[0]
for prop in ("version", "AvailableSourceTypes", "AvailableCursorModes"):
    v = bus.call_sync(P, O, "org.freedesktop.DBus.Properties", "Get", GLib.Variant("(ss)", (SC, prop)), None, 0, 20000)
    print(prop, v.unpack(), flush=True)
code, r = request("CreateSession", "(a{sv})", session_handle_token=GLib.Variant("s", "s1"))
session = r["session_handle"]
t = time.monotonic()
request("SelectSources", "(oa{sv})", session, types=GLib.Variant("u", 1), cursor_mode=GLib.Variant("u", 2))
code, r = request("Start", "(osa{sv})", session, "")
print("escolha em", round(time.monotonic() - t, 3), "s")
node, props = r["streams"][0]
fds = bus.call_with_unix_fd_list_sync(P, O, SC, "OpenPipeWireRemote", GLib.Variant("(oa{sv})", (session, {})), None, 0, 20000, None)
fd = fds[1].get(0)
f = Gst.DeviceProviderFactory.find("pipewiredeviceprovider")
prov = f.get()
prov.set_property("fd", fd)
print("provedor", prov.start())
for d in prov.get_devices():
    print("no", d.get_property("id"), d.get_property("serial"), d.get_device_class(), d.get_properties().to_string()[:1500])
    print("  caps", d.get_caps().to_string()[:600] if d.get_caps() else None)
serial = [d.get_property("serial") for d in prov.get_devices()][0]
pipe = Gst.parse_launch(
    f"pipewiresrc name=s fd={fd} target-object={serial} on-disconnect=none min-buffers=4 "
    "stream-properties=p,node.dont-fallback=true,node.dont-move=true ! "
    "video/x-raw,format={BGRx,BGRA,RGBx,RGBA},max-framerate=[1/1,60/1] ! appsink name=a sync=false max-buffers=1 drop=true")
pipe.set_state(Gst.State.PLAYING)
a = pipe.get_by_name("a")
begin = time.monotonic(); n = 0; first = None; caps = None; ages = []
while time.monotonic() - begin < 4:
    s = a.try_pull_sample(200 * Gst.MSECOND)
    if s is None: continue
    if first is None:
        first = time.monotonic() - begin; caps = s.get_caps().to_string()
        b = s.get_buffer(); print("memoria", b.n_memory(), [b.peek_memory(i).allocator.mem_type if b.peek_memory(i).allocator else None for i in range(b.n_memory())])
    ages.append(time.monotonic_ns() - s.get_buffer().pts)
    n += 1
ages.sort()
print("primeiro em", first, "quadros", n, "caps", caps)
print("idade ao chegar, ms: mediana", ages[len(ages)//2]/1e6 if ages else None, "maior", ages[-1]/1e6 if ages else None)
m = pipe.get_bus().pop_filtered(Gst.MessageType.ERROR)
print("erro", m.parse_error() if m else None)
gone = []
bus.signal_subscribe(P, "org.freedesktop.portal.Session", "Closed", session, None, 0, lambda *x: gone.append(time.monotonic()))
print("desligando a saida", flush=True)
t = time.monotonic()
os.system("swaymsg output HEADLESS-1 unplug || swaymsg output HEADLESS-1 disable")
while time.monotonic() - t < 5 and not gone:
    GLib.MainContext.default().iteration(False); time.sleep(0.01)
print("sessao fechada", round(gone[0]-t, 3) if gone else "nunca")
m = pipe.get_bus().pop_filtered(Gst.MessageType.ERROR | Gst.MessageType.EOS)
print("depois, no barramento do gst:", m.type if m else None, m.parse_error() if m and m.type == Gst.MessageType.ERROR else "")
print("aparelhos", [d.get_property("id") for d in prov.get_devices()])
PY
export HOME="$R/home" XDG_RUNTIME_DIR="$R/run" XDG_CONFIG_HOME="$R/config" XDG_CURRENT_DESKTOP=sway XDG_SESSION_TYPE=wayland \
  WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 LIBSEAT_BACKEND=noop
cat >"$R/tudo.sh" <<'SH'
set -x
pipewire >"$HOME/pipewire.log" 2>&1 &
sleep 0.5; wireplumber >"$HOME/wireplumber.log" 2>&1 &
sway -c "$XDG_CONFIG_HOME/sway/config" -d >"$HOME/sway.log" 2>&1 &
for i in $(seq 50); do ls "$XDG_RUNTIME_DIR"/wayland-1 >/dev/null 2>&1 && break; sleep 0.1; done
ls "$XDG_RUNTIME_DIR"
export WAYLAND_DISPLAY=wayland-1 SWAYSOCK=$(ls "$XDG_RUNTIME_DIR"/sway-ipc.* | head -1)
swaymsg -t get_outputs | head -30
/usr/libexec/xdg-desktop-portal-wlr -l DEBUG >"$HOME/wlr.log" 2>&1 &
sleep 1; /usr/libexec/xdg-desktop-portal -v >"$HOME/portal.log" 2>&1 &
sleep 1
gst-launch-1.0 -q videotestsrc pattern=ball ! video/x-raw,width=1280,height=720,framerate=60/1 ! waylandsink >"$HOME/janela.log" 2>&1 &
sleep 2
timeout 90 python3 "$1/portal.py"
echo "saida $?"
wpctl status | head -60
kill $(jobs -p)
SH
timeout 200 dbus-run-session -- bash "$R/tudo.sh" "$R" 2>&1
for l in portal wlr sway wireplumber pipewire janela; do echo "--- $l"; tail -n 45 "$R/home/$l.log"; done
say fim
exit 0
