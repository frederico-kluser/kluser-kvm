//! Mede quanto tempo um computador leva para aparecer.
//!
//! ```text
//! descoberta interfaces                  lista as interfaces
//! descoberta anunciar <interface>        fica visível por 2 minutos
//! descoberta procurar <interface> [30]   procura várias vezes, cada uma do zero
//! ```

use std::time::Duration;

use kkvm_discovery::{Announcement, Browser, LIFETIME, Sighting, is_blocked};
use kkvm_lab::{Report, Samples};
use kkvm_net::Interface;
use tokio::time::{Instant, timeout};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut choices = Interface::list();
    choices.push(Interface::loopback());
    let interface = args
        .get(1)
        .and_then(|name| choices.iter().find(|i| i.name == *name || i.label == *name));
    match (args.first().map(String::as_str), interface) {
        (Some("anunciar"), Some(interface)) => {
            let one = Announcement::start(interface, "Ensaio", 20000, false)?;
            println!("no ar como {}", one.instance());
            tokio::time::sleep(LIFETIME).await;
        }
        (Some("procurar"), Some(interface)) => {
            println!("bloqueado pelo sistema: {}", is_blocked(interface));
            let rounds: u32 = args.get(2).map_or(Ok(30), |n| n.parse())?;
            let mut samples = Samples::default();
            let mut report = Report::new("Descoberta na rede local", 0)
                .with("interface", format!("{:?}", interface.kind));
            report.trials = rounds;
            for _ in 0..rounds {
                let start = Instant::now();
                let mut browser = Browser::start(interface)?;
                let seen = async { while !matches!(browser.next().await, Sighting::Found(_)) {} };
                match timeout(Duration::from_secs(10), seen).await {
                    Ok(()) => samples.add(start.elapsed()),
                    Err(_) => report.discarded += 1,
                }
            }
            let limit = Duration::from_secs(3);
            report.add(
                "começo da procura → primeiro computador",
                &samples,
                Some(limit),
            );
            println!("{report}");
        }
        _ => {
            for i in &choices {
                println!("{:?}\t{}\t{}\t{:?}", i.kind, i.name, i.label, i.subnets);
            }
        }
    }
    Ok(())
}
