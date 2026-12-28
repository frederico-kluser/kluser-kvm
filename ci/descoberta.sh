#!/usr/bin/env bash
# Dois processos em redes Linux ligadas apenas uma à outra, sem rota de saída.
set -euo pipefail
if [[ ${RUNNER_ENVIRONMENT:-} != github-hosted && ${KKVM_VM_DESCARTAVEL:-} != 1 ]]; then
  echo 'Execute em um runner ou em uma VM descartável.' >&2
  exit 2
fi
test -x target/debug/examples/medir
lab="kkvm-$$"
ip netns add "$lab-1"
trap 'ip netns del "$lab-1"' EXIT
ip netns add "$lab-2"
trap 'ip netns del "$lab-1"; ip netns del "$lab-2"' EXIT
ip link add kkvm0 netns "$lab-1" type veth peer name kkvm0 netns "$lab-2"
for n in 1 2; do
  ip -n "$lab-$n" link set lo up
  ip -n "$lab-$n" addr add "192.0.2.$n/24" dev kkvm0
  ip -n "$lab-$n" link set kkvm0 up
done
# A notificação da portadora da segunda ponta pode chegar depois do comando de ativação.
for n in 1 2; do
  for i in {1..100}; do
    if ip -n "$lab-$n" link show kkvm0 | grep -q 'state UP'; then break; fi
    sleep 0.05
  done
  ip -n "$lab-$n" link show kkvm0 | grep -q 'state UP'
done
python3 - "$lab" <<'PY'
import math
import subprocess
import sys
import time

def run(role, side, port):
    return ["ip", "netns", "exec", f"{sys.argv[1]}-{side}",
            "target/debug/examples/medir", role, str(side), str(port)]

samples = []
for i in range(30):
    source = 1 + i % 2
    port = 20001 + i
    start = time.monotonic()
    with subprocess.Popen(run("anunciar", source, port), stdin=subprocess.PIPE) as ad:
        try:
            result = subprocess.run(run("procurar", 3-source, port), timeout=8)
            elapsed = math.ceil((time.monotonic() - start) * 1000)
            if result.returncode not in [0, 2]:
                result.check_returncode()
            samples.append(elapsed if result.returncode == 0 else math.inf)
        finally:
            ad.stdin.close()
            if ad.wait(timeout=3) != 0:
                sys.exit("Falhou o processo de anúncio.")
samples.sort()
within = sum(ms <= 3000 for ms in samples)
print(f"Descoberta mDNS em até 3 s: {within}/{len(samples)}")
for p in (50, 95, 99):
    print(f"p{p}: {samples[math.ceil(len(samples)*p/100)-1]} ms")
if within * 100 < len(samples) * 95:
    sys.exit("Abaixo da meta.")
PY
