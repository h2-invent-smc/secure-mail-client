//! Der Prozess aus `bild::worker` einzeln, für die Tests. Ausgeliefert wird er
//! nicht; dort startet die App sich selbst.

fn main() {
    // Nur für die Tests: hängen, abstürzen, falsch antworten.
    match std::env::var("BILD_TEST").as_deref() {
        Ok("haengt") => std::thread::sleep(std::time::Duration::from_secs(60)),
        Ok("stirbt") => std::process::exit(3),
        Ok("falsch") => print!("{}", "x".repeat(100)),
        _ => bild::worker(),
    }
}
