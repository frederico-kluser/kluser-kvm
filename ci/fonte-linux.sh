# Uma fonte de teste na infraestrutura privada de ci/pipewire.sh.
[[ $HOME == "$XDG_RUNTIME_DIR" && -z ${DISPLAY:-} && $0 != "$BASH_SOURCE" ]] || exit 2
gst-launch-1.0 -q videotestsrc is-live=true pattern=smpte ! \
  video/x-raw,format=BGRx,width=640,height=360,framerate=30/1 ! \
  pipewiresink mode=provide stream-properties='props,node.name=kkvm-lab,media.class=Video/Source,media.role=Screen' \
  >/dev/null 2>&1 &
export KKVM_FONTE
KKVM_FONTE=$(python3 - <<'PY'
import json, subprocess, time
for _ in range(100):
    for item in json.loads(subprocess.check_output(["pw-dump"])):
        props = (item.get("info") or {}).get("props", {})
        if props.get("node.name") == "kkvm-lab":
            print(item["id"], props["object.serial"])
            raise SystemExit
    time.sleep(.05)
raise SystemExit("O PipeWire não publicou a imagem de teste.")
PY
)
