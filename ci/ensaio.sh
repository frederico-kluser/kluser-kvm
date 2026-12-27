#!/usr/bin/env bash
# Correções do #6: compila, testa e mostra que cada teste novo falha sem a correção dele.
set -uo pipefail
bash ci/dependencias-linux.sh > /dev/null
cargo clippy -p kkvm-platform-linux -p kkvm-agent -p kkvm-ui --all-targets --locked -- -D warnings 2>&1 | grep -v "Compiling\|Checking\|Download" | head -300
[ "${PIPESTATUS[0]}" = 0 ] || exit 1
cargo test -p kkvm-platform-linux --locked --test x11 --test wayland --test x11_completo --lib 2>&1 | grep -v "Compiling\|Download" | tee "$SAIDA/testes.txt" | tail -400
echo "== fim dos testes: ${PIPESTATUS[0]}"

cat > "$RUNNER_TEMP/mutar.py" <<'PY'
import sys
path, old, new = sys.argv[1:4]
text = open(path, encoding='utf-8').read()
assert text.count(old) == 1, (path, text.count(old), old)
open(path, 'w', encoding='utf-8').write(text.replace(old, new))
PY
C=crates/platform-linux/src
sem() { # nome, arquivo, trecho, troca, alvo (--test x11), testes...
  local nome=$1 arquivo=$2 velho=$3 novo=$4 alvo=$5; shift 5
  cp "$arquivo" "$RUNNER_TEMP/original"
  if python3 "$RUNNER_TEMP/mutar.py" "$arquivo" "$velho" "$novo"; then
    for teste in "$@"; do
      timeout 300 cargo test -p kkvm-platform-linux --locked $alvo -- --exact "$teste" > "$RUNNER_TEMP/saida.txt" 2>&1
      local fim=$?
      echo "MUTANTE $nome | $teste | fim $fim | $(grep -E '^error|panicked|test result|não chegou|assert' -A1 "$RUNNER_TEMP/saida.txt" | head -6 | tr '\n' ' ' | cut -c1-420)"
    done
  fi
  cp "$RUNNER_TEMP/original" "$arquivo"; touch "$arquivo"
}
sem "1 sem perguntar ao GNOME" $C/wayland/gnome.rs 'ask(environment, bus).await.unwrap_or(false)' '{ let _ = ask(environment, bus).await; true }' "--test wayland" gnome_que_nao_devolve_sozinho_so_recebe
sem "2 atalho como F8" $C/wayland/watch.rs 'sink.stop();' 'sink.key(kkvm_platform::KeyUsage::keyboard(0x41), kkvm_platform::Phase::Down);' "--test wayland" quem_recebe_para_pelo_atalho_global atalho_global_para_o_controle
sem "4 sem ouvir a raiz" $C/x11/capture.rs 'if holding && changed.window == self.hold.link.root' 'if holding && changed.window == NONE' "--test x11" tela_que_muda_de_tamanho_encerra
sem "5 sem reservar" $C/x11/capture.rs '        for modifiers in EACH_MODIFIERS {
            grab_key(&self.link, code, modifiers.into())?;
        }
        Ok(())' '        let _ = code;
        Ok(())' "--test x11" tecla_mantida_no_fim_nao_repete_aqui tecla_apertada_no_instante_do_fim_nao_repete_aqui tecla_mantida_quando_a_captura_cai_para_de_repetir
sem "5 só com ANY" $C/x11/capture.rs '        for modifiers in EACH_MODIFIERS {
            grab_key(&self.link, code, modifiers.into())?;
        }
        Ok(())' '        grab_key(&self.link, code, ModMask::ANY)?;
        Ok(())' "--test x11" tecla_mantida_no_fim_nao_repete_aqui
sem "5 sem a reserva tardia" $C/x11/capture.rs 'self.hold.keep(key.detail)?;' '' "--test x11" tecla_apertada_no_instante_do_fim_nao_repete_aqui
sem "5 sem a cauda depois da queda" $C/x11/capture.rs '            // Falta a cauda das teclas mantidas. Sem conexão ou sem sessão, volta na hora.
            let _ = self.follow(wake);' '' "--test x11" tecla_mantida_quando_a_captura_cai_para_de_repetir
sem "5 bloqueio com reservas" $C/x11/capture.rs '    fn surrender(&self) {
' '    fn surrender(&self) {
        if true {
            self.release();
            return;
        }
' "--test x11" bloqueio_troca_e_suspensao_devolvem_o_teclado_e_encerram bloqueio_logo_depois_da_saida_tambem_devolve_o_teclado
sem "6 pergunta antes" $C/pressed.rs '        if let Some(index) = self' '        if !is_physical()? {
            return Ok(false);
        }
        let is_physical = || Ok::<_, E>(true);
        if let Some(index) = self' "--test x11" soltura_de_um_teclado_desligado_ainda_chega
sem "7 pedidos até acabar" $C/x11/inject.rs '        let limit = i64::from(i16::MAX);
        let pixels = |left: &mut Steps, amount| {
            let whole = left.take(amount, SUBPIXEL);
            whole.clamp(-limit, limit) as i16
        };
        let [x, y] = &mut self.motion;
        let (dx, dy) = (pixels(x, dx), pixels(y, dy));
        if (dx, dy) != (0, 0) {
            self.fake(MOTION_NOTIFY_EVENT, 1, dx, dy)?;
        }' '        let mut left = [
            self.motion[0].take(dx, SUBPIXEL),
            self.motion[1].take(dy, SUBPIXEL),
        ];
        while left != [0, 0] {
            let step = left.map(|v| v.clamp(-i64::from(i16::MAX), i64::from(i16::MAX)) as i16);
            self.fake(MOTION_NOTIFY_EVENT, 1, step[0], step[1])?;
            left = [left[0] - i64::from(step[0]), left[1] - i64::from(step[1])];
        }' "--test x11" move_o_ponteiro_com_fracao_e_por_monitor
sem "8 queda do barramento ignorada" $C/session.rs '    while let Some(Ok(message)) = signals.next().await {
        if leaves(&message, &path) {
            break;
        }
    }
    Some(())' '    loop {
        if leaves(&signals.next().await?.ok()?, &path) {
            return Some(());
        }
    }' "--test x11" queda_do_barramento_do_sistema_encerra

# O que o servidor faz com cada grab quando a tela encolhe e ninguém ouve.
python3 "$RUNNER_TEMP/mutar.py" $C/x11/capture.rs 'if holding && changed.window == self.hold.link.root' 'if holding && changed.window == NONE'
cat >> crates/platform-linux/tests/x11.rs <<'RS'

#[test]
fn diagnostico() {
    let Some(server) = Server::start() else {
        return;
    };
    let (other, hands) = (server.client(), Hands::on(&server));
    hands.motion(WIDTH, HEIGHT);
    until("canto", || other.pointer() == (WIDTH - 1, HEIGHT - 1));
    let (tap, log) = recorder();
    let mut capture = server.platform().capture().unwrap();
    capture.start(CONTROL, tap).unwrap();
    log.engaged();
    server.resize(WIDTH / 2, HEIGHT / 2);
    std::thread::sleep(Duration::from_millis(500));
    eprintln!(
        "DIAGNOSTICO teclado {:?}, ponteiro {:?}, avisos {:?}",
        other.try_keyboard(),
        other.try_pointer(),
        log.rest()
    );
}
RS
cargo test -p kkvm-platform-linux --locked --test x11 -- --exact diagnostico --nocapture 2>&1 | grep -a "DIAGNOSTICO\|error\|test result"
