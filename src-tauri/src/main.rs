// Unter Windows im Release kein zusätzliches Konsolenfenster öffnen.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Eigener Prozess für fremde Bilder: vor allem anderen und ohne App (#215).
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == secure_mail_client_lib::IMAGE_ARG)
    {
        return secure_mail_client_lib::image_worker();
    }
    // Linux: vor allem anderen (noch einfädig), siehe linux_env (#161).
    #[cfg(target_os = "linux")]
    secure_mail_client_lib::linux_env::apply();
    secure_mail_client_lib::run()
}
