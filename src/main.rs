use cosmic::iced::Size;
use cosmic_ext_contacts::app::{App, Cli, DEFAULT_SIZE};
use cosmic_ext_contacts::guard;

const USAGE: &str = "usage: cosmic-ext-contacts [show BOOK-UID CONTACT-UID]";

fn main() {
    if let Err(e) = guard::check_process_env() {
        eprintln!("{} refusing to start: {e}", cosmic_ext_contacts::clock());
        std::process::exit(2);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] => Cli::none(),
        ["show", book, uid] => Cli::show(book, uid),
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    let settings = cosmic::app::Settings::default()
        .size(Size::new(DEFAULT_SIZE.0, DEFAULT_SIZE.1))
        .size_limits(
            cosmic::iced::Limits::NONE
                .min_width(360.0)
                .min_height(480.0),
        );
    if let Err(e) = cosmic::app::run_single_instance::<App>(settings, cli) {
        eprintln!("{} the window stopped: {e}", cosmic_ext_contacts::clock());
        std::process::exit(1);
    }
}
