fn main() {
    println!("==========================================================");
    println!("=== INICIANDO MOTOR DE RENDERIZADO ASÍNCRONO MULTIHILO ===");
    println!("==========================================================");

    let args: Vec<String> = std::env::args().collect();
    let url_opt = if args.len() > 1 {
        Some(args[1].clone())
    } else {
        None
    };

    // Estilos por defecto del agente de usuario (User Agent Stylesheet)
    let default_rules = browser_core::parse_css(r#"
        body { background-color: #2e3440; width: 800px; }
        div { height: 100px; }
    "#);

    println!("\n[Hilo Principal] Lanzando ventana de WGPU y bucle de eventos...");
    println!("La descarga de red, el parseo a DOM, la ejecución de JS y la");
    println!("resolución de Layout se ejecutarán de forma asíncrona en un hilo separado.");

    let (to_js_tx, to_js_rx) = crossbeam_channel::unbounded::<browser_gpu::LogicThreadMsg>();

    let to_js_tx_clone = to_js_tx.clone();
    std::thread::spawn(move || {
        use std::io::{self, BufRead};
        let stdin = io::stdin();
        println!("\n--- [CONSOLA INTERACTIVA JS] Escribe un comando o script para evaluar y presiona Enter ---");
        for line in stdin.lock().lines() {
            if let Ok(code) = line {
                let trimmed = code.trim();
                if !trimmed.is_empty() {
                    println!("[Consola] Enviando script para evaluar: {}", trimmed);
                    to_js_tx_clone.send(browser_gpu::LogicThreadMsg::ScriptTask(trimmed.to_string())).ok();
                }
            }
        }
    });
    
    browser_gpu::run_browser_async_with_channels(url_opt, default_rules, to_js_tx, to_js_rx);
}
