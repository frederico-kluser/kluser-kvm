#!/usr/bin/env bash
# O que o servidor faz com cada grab quando a tela encolhe, ninguém ouve, e outra janela muda depois.
set -uo pipefail
bash ci/dependencias-linux.sh > /dev/null
python3 - <<'PY'
p='crates/platform-linux/src/x11/capture.rs'
t=open(p,encoding='utf-8').read()
old='if holding && changed.window == self.hold.link.root'
assert t.count(old)==1
open(p,'w',encoding='utf-8').write(t.replace(old,'if holding && changed.window == NONE'))
PY
cat >> crates/platform-linux/tests/x11.rs <<'RS'

#[test]
fn diagnostico() {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt as _};
    let Some(server) = Server::start() else {
        return;
    };
    let app = App::on(&server);
    let (other, hands) = (server.client(), Hands::on(&server));
    hands.motion(WIDTH, HEIGHT);
    until("canto", || other.pointer() == (WIDTH - 1, HEIGHT - 1));
    let (tap, log) = recorder();
    let mut capture = server.platform().capture().unwrap();
    capture.start(CONTROL, tap).unwrap();
    log.engaged();
    let tell = |when: &str| {
        eprintln!(
            "DIAGNOSTICO {when}: teclado {:?}, ponteiro {:?}",
            other.try_keyboard(),
            other.try_pointer(),
        );
    };
    let shake = |x| {
        let changes = ConfigureWindowAux::new().x(x);
        app.client.conn.configure_window(app.window, &changes).unwrap();
        app.client.conn.flush().unwrap();
        app.client.sync();
    };
    shake(3);
    tell("outra janela muda, tela do mesmo tamanho");
    server.resize(WIDTH / 2, HEIGHT / 2);
    std::thread::sleep(Duration::from_millis(300));
    tell("a tela encolheu");
    shake(5);
    tell("e outra janela mudou de lugar");
    std::thread::sleep(Duration::from_millis(300));
    eprintln!("DIAGNOSTICO avisos {:?}", log.rest());
}
RS
cargo test -p kkvm-platform-linux --locked --test x11 -- --exact diagnostico --nocapture 2>&1 | grep -a "DIAGNOSTICO\|error\|-->\|test result"
