use std::env;
use browser_core::fetch_secure_html;

#[tokio::main]
async fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        eprintln!("Usage: cargo run --bin fetch <HTTPS_URL>");
        std::process::exit(1);
    }

    let url = &args[1];
    println!("Fetching URL securely and privately: {}", url);

    match fetch_secure_html(url).await {
        Ok(html) => {
            println!("--- SUCCESS! HTML Body (truncated to 500 chars) ---");
            let truncated = if html.len() > 500 {
                format!("{}...", &html[..500])
            } else {
                html
            };
            println!("{}", truncated);
        }
        Err(e) => {
            eprintln!("Error fetching page: {}", e);
            std::process::exit(1);
        }
    }
}
