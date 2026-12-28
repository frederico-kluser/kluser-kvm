# Biblioteca comum aos ensaios de descoberta e do DEB. Apenas um cabo
# virtual une essas redes. Os dispositivos do hospedeiro ficam de fora.
[[ $EUID == 0 && ( ${RUNNER_ENVIRONMENT:-} == github-hosted || ${KKVM_VM_DESCARTAVEL:-} == 1 ) ]] || exit 2
lab="kkvm-$$"
ip netns add "$lab-1"
trap 'ip netns del "$lab-1"' EXIT
ip netns add "$lab-2"
clear_lab_networks() {
  for n in 1 2; do
    ip netns pids "$lab-$n" | xargs --no-run-if-empty kill -TERM 2>/dev/null || true
    ip netns del "$lab-$n"
  done
}
trap clear_lab_networks EXIT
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
