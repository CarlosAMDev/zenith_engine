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
    
    browser_gpu::run_browser_async(url_opt, default_rules);
}
