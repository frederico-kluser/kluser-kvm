//! As duas pontas da sessão pedem credenciais quase ao mesmo tempo.
use kkvm_signal::files::Folder;
use kkvm_signal::hub::Usage;

#[test]
fn gravacoes_simultaneas_ou_atrasadas_nao_perdem_a_cota() {
    let path = tempfile::tempdir().unwrap();
    let folder = Folder::open(path.path()).unwrap();
    let month = 202612;
    let start = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for issued in 1..=8 {
            let (folder, start) = (&folder, &start);
            scope.spawn(move || {
                start.wait();
                folder.set_usage(Usage { month, issued }).unwrap();
            });
        }
    });
    folder.set_usage(Usage { month, issued: 2 }).unwrap();
    assert_eq!(folder.usage().unwrap().issued, 8);
    folder
        .set_usage(Usage {
            month: 202701,
            issued: 1,
        })
        .unwrap();
    assert!(folder.set_usage(Usage { month, issued: 9 }).is_err());
    let now = folder.usage().unwrap();
    assert_eq!((now.month, now.issued), (202701, 1));
}
