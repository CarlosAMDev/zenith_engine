use std::sync::{Arc, Mutex};
use std::rc::Rc;
use std::cell::RefCell;
use rquickjs::{Context, Runtime, Object, Function, Coerced};
use rquickjs::object::Accessor;
use rquickjs::function::Rest;
use html_parser::NodeData;

/// Resultado de la evaluación de un script de JavaScript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsEvaluationResult {
    /// El valor de retorno final del script (si fue exitoso).
    pub result: String,
    /// Los mensajes capturados de `console.log(...)`, `console.warn(...)`, etc.
    pub logs: Vec<String>,
    /// El mensaje de error si la ejecución falló.
    pub error: Option<String>,
}

/// Mensajes de petición enviados al hilo de ejecución de JavaScript.
pub enum JsRequest {
    ScriptTask(String),
    ResolveFetch {
        id: usize,
        success: bool,
        data: String,
    },
    ExecutePendingJobs,
    TriggerClick {
        target_node_ptr: usize,
        x: f32,
        y: f32,
    },
}

/// Mensajes de respuesta recibidos del hilo de ejecución de JavaScript.
pub enum JsResponse {
    EvaluationResult(Result<JsEvaluationResult, String>),
    FetchResolved,
    PendingJobsExecuted,
    ClickProcessed,
}

/// Wrapper para poder enviar el DOMTree no-Send al hilo de JS de forma segura.
/// Garantizamos que no hay acceso concurrente ya que el hilo lógico se bloquea
/// esperando los resultados de evaluación antes de leer o modificar el DOM.
#[derive(Clone)]
struct SendDomTree(html_parser::DOMTree);
unsafe impl Send for SendDomTree {}
unsafe impl Sync for SendDomTree {}

/// Motor de JavaScript seguro basado en QuickJS.
pub struct JsEngine {
    req_tx: crossbeam_channel::Sender<JsRequest>,
    res_rx: crossbeam_channel::Receiver<JsResponse>,
    logs: Arc<Mutex<Vec<String>>>,
    pub dom_tree: html_parser::DOMTree,
}

fn format_panic(err: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = err.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = err.downcast_ref::<String>() {
        s.clone()
    } else {
        "Unknown panic".to_string()
    }
}

impl JsEngine {
    /// Inicializa un nuevo motor de JavaScript seguro con límites de memoria y pila, y el DOMTree activo.
    pub fn new(dom_tree: html_parser::DOMTree) -> Result<Self, String> {
        Self::new_with_fetch(dom_tree, |_, _| {})
    }

    /// Inicializa el motor JS con soporte para una función fetch personalizada.
    pub fn new_with_fetch<F>(dom_tree: html_parser::DOMTree, on_fetch: F) -> Result<Self, String>
    where
        F: Fn(usize, String) + Send + Sync + 'static,
    {
        let (req_tx, req_rx) = crossbeam_channel::unbounded::<JsRequest>();
        let (res_tx, res_rx) = crossbeam_channel::unbounded::<JsResponse>();
        let logs = Arc::new(Mutex::new(Vec::new()));

        let logs_clone = Arc::clone(&logs);
        let send_dom = SendDomTree(dom_tree.clone());
        let on_fetch_arc = Arc::new(on_fetch);

        let (init_tx, init_rx) = crossbeam_channel::unbounded::<Result<(), String>>();

        std::thread::spawn(move || {
            let init_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let runtime = Runtime::new().map_err(|e| e.to_string())?;
                
                // Configuración de límites de seguridad:
                runtime.set_memory_limit(16 * 1024 * 1024);
                runtime.set_max_stack_size(512 * 1024);

                let context = Context::full(&runtime).map_err(|e| e.to_string())?;

                let logs_inner = Arc::clone(&logs_clone);
                let send_dom_inner = send_dom.clone();
                let on_fetch_inner = Arc::clone(&on_fetch_arc);

                context.with(|ctx| {
                    let globals = ctx.globals();
                    let console = Object::new(ctx.clone()).unwrap();

                    // Binding para console.log
                    let log_fn_logs = Arc::clone(&logs_inner);
                    let log_fn = Function::new(ctx.clone(), move |args: Rest<Coerced<String>>| {
                        let msg = args
                            .0
                            .into_iter()
                            .map(|coerced| coerced.0)
                            .collect::<Vec<String>>()
                            .join(" ");
                        println!("{}", msg);
                        if let Ok(mut l) = log_fn_logs.lock() {
                            l.push(msg);
                        }
                    })
                    .unwrap();

                    // Binding para console.info
                    let info_fn_logs = Arc::clone(&logs_inner);
                    let info_fn = Function::new(ctx.clone(), move |args: Rest<Coerced<String>>| {
                        let msg = args
                            .0
                            .into_iter()
                            .map(|coerced| coerced.0)
                            .collect::<Vec<String>>()
                            .join(" ");
                        println!("{}", msg);
                        if let Ok(mut l) = info_fn_logs.lock() {
                            l.push(msg);
                        }
                    })
                    .unwrap();

                    // Binding para console.warn
                    let warn_fn_logs = Arc::clone(&logs_inner);
                    let warn_fn = Function::new(ctx.clone(), move |args: Rest<Coerced<String>>| {
                        let msg = format!(
                            "[WARN] {}",
                            args.0
                                .into_iter()
                                .map(|coerced| coerced.0)
                                .collect::<Vec<String>>()
                                .join(" ")
                        );
                        eprintln!("{}", msg);
                        if let Ok(mut l) = warn_fn_logs.lock() {
                            l.push(msg);
                        }
                    })
                    .unwrap();

                    // Binding para console.error
                    let error_fn_logs = Arc::clone(&logs_inner);
                    let error_fn = Function::new(ctx.clone(), move |args: Rest<Coerced<String>>| {
                        let msg = format!(
                            "[ERROR] {}",
                            args.0
                                .into_iter()
                                .map(|coerced| coerced.0)
                                .collect::<Vec<String>>()
                                .join(" ")
                        );
                        eprintln!("{}", msg);
                        if let Ok(mut l) = error_fn_logs.lock() {
                            l.push(msg);
                        }
                    })
                    .unwrap();

                    console.set("log", log_fn).unwrap();
                    console.set("info", info_fn).unwrap();
                    console.set("warn", warn_fn).unwrap();
                    console.set("error", error_fn).unwrap();
                    globals.set("console", console).unwrap();

                    globals
                        .set(
                            "add_rust",
                            Function::new(ctx.clone(), |a: f64, b: f64| a + b),
                        )
                        .unwrap();

                    globals
                        .set(
                            "greet_rust",
                            Function::new(ctx.clone(), |name: String| {
                                format!("Hello, {}! (from Rust)", name)
                            }),
                        )
                        .unwrap();

                    globals
                        .set(
                            "panic_rust",
                            Function::new(ctx.clone(), || -> () {
                                panic!("Intentional Rust panic inside JS context!");
                            }),
                        )
                        .unwrap();

                    // Exponer objeto global `document` con `getElementById`
                    let document = Object::new(ctx.clone()).unwrap();
                    let get_element_by_id = create_get_element_by_id(ctx.clone(), send_dom_inner.0.clone()).unwrap();
                    document.set("getElementById", get_element_by_id).unwrap();
                    globals.set("document", document).unwrap();

                    // Exponer la función privada _rust_fetch
                    let on_fetch_clone = Arc::clone(&on_fetch_inner);
                    globals
                        .set(
                            "_rust_fetch",
                            Function::new(ctx.clone(), move |id: usize, url: String| {
                                on_fetch_clone(id, url);
                            }),
                        )
                        .unwrap();
                });

                // Registrar e inicializar la API fetch global
                let init_fetch_js = r#"
                    globalThis.__pending_fetches = new Map();
                    globalThis.__fetch_id_counter = 0;

                    globalThis.fetch = function(url) {
                        return new Promise((resolve, reject) => {
                            let id = globalThis.__fetch_id_counter++;
                            globalThis.__pending_fetches.set(id, { resolve, reject });
                            _rust_fetch(id, url);
                        });
                    };
                "#;
                context.with(|ctx| {
                    let _ = ctx.eval::<rquickjs::Value, _>(init_fetch_js);
                });

                Ok((runtime, context))
            }));

            let (runtime, context) = match init_res {
                Ok(Ok(engine_tuple)) => {
                    init_tx.send(Ok(())).ok();
                    engine_tuple
                }
                Ok(Err(e)) => {
                    init_tx.send(Err(e)).ok();
                    return;
                }
                Err(panic_payload) => {
                    let panic_msg = format_panic(panic_payload);
                    init_tx.send(Err(format!("JS initialization panicked: {}", panic_msg))).ok();
                    return;
                }
            };

            while let Ok(req) = req_rx.recv() {
                let response = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    match req {
                        JsRequest::ScriptTask(script) => {
                            if let Ok(mut l) = logs_clone.lock() {
                                l.clear();
                            }

                            let eval_result = context.with(|ctx| {
                                ctx.eval::<rquickjs::Value, _>(script.as_str())
                                    .map(|val| {
                                        if val.is_null() {
                                            "null".to_string()
                                        } else if val.is_undefined() {
                                            "undefined".to_string()
                                        } else {
                                            val.get::<Coerced<String>>()
                                                .map(|coerced| coerced.0)
                                                .unwrap_or_else(|_| "Representation Error".to_string())
                                        }
                                    })
                            });

                            let logs_res = if let Ok(l) = logs_clone.lock() {
                                l.clone()
                            } else {
                                Vec::new()
                            };

                            let res = match eval_result {
                                Ok(res_str) => JsEvaluationResult {
                                    result: res_str,
                                    logs: logs_res,
                                    error: None,
                                },
                                Err(e) => JsEvaluationResult {
                                    result: String::new(),
                                    logs: logs_res,
                                    error: Some(e.to_string()),
                                },
                            };
                            JsResponse::EvaluationResult(Ok(res))
                        }
                        JsRequest::ResolveFetch { id, success, data } => {
                            context.with(|ctx| {
                                let resolve_helper = r#"
                                    (id, success, data) => {
                                        let pending = globalThis.__pending_fetches.get(id);
                                        if (pending) {
                                            globalThis.__pending_fetches.delete(id);
                                            if (success) {
                                                pending.resolve(data);
                                            } else {
                                                pending.reject(data);
                                            }
                                        }
                                    }
                                "#;
                                if let Ok(helper_val) = ctx.eval::<rquickjs::Function, _>(resolve_helper) {
                                    let _ = helper_val.call::<_, ()>((id, success, data));
                                }
                            });
                            while let Ok(true) = runtime.execute_pending_job() {}
                            JsResponse::FetchResolved
                        }
                        JsRequest::ExecutePendingJobs => {
                            while let Ok(true) = runtime.execute_pending_job() {}
                            JsResponse::PendingJobsExecuted
                        }
                        JsRequest::TriggerClick { target_node_ptr, x, y } => {
                            context.with(|ctx| {
                                if let Some(target_node) = find_node_by_ptr(&send_dom.0.root, target_node_ptr) {
                                    let mut current = Some(target_node);
                                    while let Some(node) = current {
                                        let node_borrow = node.borrow();
                                        if let Some(listeners) = node_borrow.event_listeners.0.get("click") {
                                            for listener_any in listeners {
                                                if let Some(persistent_cb) = listener_any.downcast_ref::<rquickjs::Persistent<rquickjs::Function<'_>>>() {
                                                    if let Ok(cb) = persistent_cb.clone().restore(&ctx) {
                                                        let event_obj = rquickjs::Object::new(ctx.clone()).unwrap();
                                                        let _ = event_obj.set("x", x);
                                                        let _ = event_obj.set("y", y);
                                                        let _ = cb.call::<_, ()>((event_obj,));
                                                    }
                                                }
                                            }
                                        }
                                        current = node_borrow.parent.as_ref().and_then(|w| w.upgrade());
                                    }
                                }
                            });
                            while let Ok(true) = runtime.execute_pending_job() {}
                            JsResponse::ClickProcessed
                        }
                    }
                }));

                let response_msg = match response {
                    Ok(resp) => resp,
                    Err(panic_payload) => {
                        let panic_msg = format_panic(panic_payload);
                        JsResponse::EvaluationResult(Err(panic_msg))
                    }
                };

                res_tx.send(response_msg).ok();
            }
        });

        init_rx.recv().map_err(|e| e.to_string())??;

        Ok(Self {
            req_tx,
            res_rx,
            logs,
            dom_tree,
        })
    }

    /// Evalúa un script de JS en el contexto y retorna el resultado detallado.
    pub fn evaluate(&self, script: &str) -> JsEvaluationResult {
        if let Err(e) = self.req_tx.send(JsRequest::ScriptTask(script.to_string())) {
            return JsEvaluationResult {
                result: String::new(),
                logs: Vec::new(),
                error: Some(format!("Failed to send ScriptTask to JS thread: {}", e)),
            };
        }

        match self.res_rx.recv() {
            Ok(JsResponse::EvaluationResult(res)) => {
                match res {
                    Ok(eval_result) => eval_result,
                    Err(panic_msg) => JsEvaluationResult {
                        result: String::new(),
                        logs: Vec::new(),
                        error: Some(format!("JS thread panicked: {}", panic_msg)),
                    },
                }
            }
            Ok(_) => JsEvaluationResult {
                result: String::new(),
                logs: Vec::new(),
                error: Some("Received unexpected response from JS thread".to_string()),
            },
            Err(e) => JsEvaluationResult {
                result: String::new(),
                logs: Vec::new(),
                error: Some(format!("Failed to receive response from JS thread: {}", e)),
            },
        }
    }

    /// Resuelve una promesa de fetch pendiente en el contexto de JS.
    pub fn resolve_fetch(&self, id: usize, success: bool, data: &str) {
        if self.req_tx.send(JsRequest::ResolveFetch { id, success, data: data.to_string() }).is_ok() {
            let _ = self.res_rx.recv();
        }
    }

    /// Dispara un evento click en JS para el nodo indicado y realiza bubbling.
    pub fn trigger_click(&self, target_node_ptr: usize, x: f32, y: f32) -> Result<(), String> {
        if let Err(e) = self.req_tx.send(JsRequest::TriggerClick { target_node_ptr, x, y }) {
            return Err(format!("Failed to send TriggerClick to JS thread: {}", e));
        }
        match self.res_rx.recv() {
            Ok(JsResponse::ClickProcessed) => Ok(()),
            Ok(_) => Err("Received unexpected response from JS thread".to_string()),
            Err(e) => Err(format!("Failed to receive response from JS thread: {}", e)),
        }
    }

    /// Ejecuta de forma explícita las tareas pendientes en la cola de trabajos de QuickJS.
    pub fn execute_pending_jobs(&self) {
        if self.req_tx.send(JsRequest::ExecutePendingJobs).is_ok() {
            let _ = self.res_rx.recv();
        }
    }

    /// Obtiene una copia de los logs capturados.
    pub fn get_logs(&self) -> Vec<String> {
        if let Ok(l) = self.logs.lock() {
            l.clone()
        } else {
            Vec::new()
        }
    }

    /// Retorna si el DOMTree ha sido marcado como sucio (dirty) por alguna modificación desde JS.
    pub fn is_dirty(&self) -> bool {
        *self.dom_tree.dirty.borrow()
    }

    /// Restablece el flag de sucio del DOMTree.
    pub fn reset_dirty(&self) {
        *self.dom_tree.dirty.borrow_mut() = false;
    }
}

/// Helper para instanciar la función getElementById resolviendo los problemas de inferencia de lifetimes.
fn create_get_element_by_id<'js>(
    ctx: rquickjs::Ctx<'js>,
    dom_tree: html_parser::DOMTree,
) -> Result<Function<'js>, rquickjs::Error> {
    Function::new(ctx, move |ctx: rquickjs::Ctx<'js>, id: String| -> Result<Option<Object<'js>>, rquickjs::Error> {
        js_get_element_by_id(ctx, id, &dom_tree)
    })
}

/// Función auxiliar nativa expuesta en el callback del motor.
fn js_get_element_by_id<'js>(
    ctx: rquickjs::Ctx<'js>,
    id: String,
    dom_tree: &html_parser::DOMTree,
) -> Result<Option<Object<'js>>, rquickjs::Error> {
    if let Some(found_node) = find_node_by_id(&dom_tree.root, &id) {
        let borrow = found_node.borrow();
        if let NodeData::Element { name, attributes } = &borrow.data {
            let element_obj = Object::new(ctx.clone())?;
            element_obj.set("tagName", name.clone())?;
            element_obj.set("id", id.clone())?;
            
            let attrs_obj = Object::new(ctx.clone())?;
            for (k, v) in attributes {
                attrs_obj.set(k.clone(), v.clone())?;
            }
            element_obj.set("attributes", attrs_obj)?;
            
            // --- 1. Propiedad textContent con Accessor (Getter/Setter) ---
            let node_for_text = Rc::clone(&found_node);
            let dirty_for_text = Rc::clone(&dom_tree.dirty);
            
            let node_for_text_get = Rc::clone(&node_for_text);
            let getter_text = move || -> String {
                get_text_content(&node_for_text_get)
            };
            
            let node_for_text_set = Rc::clone(&node_for_text);
            let setter_text = move |new_text: String| {
                // Modificar el texto en el DOM:
                // Limpiar hijos actuales y añadir un nuevo nodo de texto único
                let mut n = node_for_text_set.borrow_mut();
                n.children.clear();
                let text_node = html_parser::Node::new(NodeData::Text { text: new_text });
                text_node.borrow_mut().parent = Some(Rc::downgrade(&node_for_text_set));
                n.children.push(text_node);
                
                // Marcar el DOMTree como sucio
                *dirty_for_text.borrow_mut() = true;
            };
            
            element_obj.prop(
                "textContent",
                Accessor::from(getter_text).set(setter_text)
            )?;

            // --- 2. Propiedad style con Accessor (Getter/Setter de style.backgroundColor) ---
            let style_obj = Object::new(ctx.clone())?;
            
            let node_for_style = Rc::clone(&found_node);
            let dirty_for_style = Rc::clone(&dom_tree.dirty);
            
            let node_for_style_get = Rc::clone(&node_for_style);
            let getter_bg = move || -> String {
                let n = node_for_style_get.borrow();
                if let NodeData::Element { attributes, .. } = &n.data {
                    if let Some(style_attr) = attributes.get("style") {
                        // Buscar background-color en la cadena de estilo inline
                        for part in style_attr.split(';') {
                            let part = part.trim();
                            if let Some(colon_idx) = part.find(':') {
                                let prop = part[..colon_idx].trim();
                                let val = part[colon_idx + 1..].trim();
                                if prop == "background-color" {
                                    return val.to_string();
                                }
                            }
                        }
                    }
                }
                String::new()
            };
            
            let node_for_style_set = Rc::clone(&node_for_style);
            let setter_bg = move |new_color: String| {
                let mut n = node_for_style_set.borrow_mut();
                if let NodeData::Element { attributes, .. } = &mut n.data {
                    let mut styles = std::collections::HashMap::new();
                    // Parsear el estilo inline actual
                    if let Some(style_attr) = attributes.get("style") {
                        for part in style_attr.split(';') {
                            let part = part.trim();
                            if !part.is_empty() {
                                if let Some(colon_idx) = part.find(':') {
                                    let prop = part[..colon_idx].trim().to_string();
                                    let val = part[colon_idx + 1..].trim().to_string();
                                    styles.insert(prop, val);
                                }
                            }
                        }
                    }
                    // Actualizar background-color
                    styles.insert("background-color".to_string(), new_color);
                    
                    // Reconstruir la cadena del atributo style
                    let style_str = styles
                        .iter()
                        .map(|(k, v)| format!("{}: {}", k, v))
                        .collect::<Vec<String>>()
                        .join("; ");
                    
                    attributes.insert("style".to_string(), style_str);
                    
                    // Marcar el DOMTree como sucio
                    *dirty_for_style.borrow_mut() = true;
                }
            };
            
            style_obj.prop(
                "backgroundColor",
                Accessor::from(getter_bg).set(setter_bg)
            )?;
            
            element_obj.set("style", style_obj)?;
            
            // --- 3. Método addEventListener ---
            let node_for_event = Rc::clone(&found_node);
            let add_event_listener = Function::new(ctx.clone(), move |ctx_cb: rquickjs::Ctx<'js>, event_type: String, callback: rquickjs::Function<'js>| -> Result<(), rquickjs::Error> {
                let mut n = node_for_event.borrow_mut();
                let persistent_callback = rquickjs::Persistent::save(&ctx_cb, callback);
                n.event_listeners.0
                    .entry(event_type)
                    .or_insert_with(Vec::new)
                    .push(Box::new(persistent_callback));
                Ok(())
            })?;
            element_obj.set("addEventListener", add_event_listener)?;
            
            return Ok(Some(element_obj));
        }
    }
    Ok(None)
}

/// Busca recursivamente un nodo por su ID en el DOM.
fn find_node_by_id(
    node: &Rc<RefCell<html_parser::Node>>,
    id: &str,
) -> Option<Rc<RefCell<html_parser::Node>>> {
    let borrow = node.borrow();
    if let NodeData::Element { attributes, .. } = &borrow.data {
        if let Some(val) = attributes.get("id") {
            if val == id {
                return Some(Rc::clone(node));
            }
        }
    }
    for child in &borrow.children {
        if let Some(found) = find_node_by_id(child, id) {
            return Some(found);
        }
    }
    None
}

/// Busca recursivamente un nodo por su dirección de puntero en el DOM.
fn find_node_by_ptr(
    node: &Rc<RefCell<html_parser::Node>>,
    target_ptr: usize,
) -> Option<Rc<RefCell<html_parser::Node>>> {
    if Rc::as_ptr(node) as usize == target_ptr {
        return Some(Rc::clone(node));
    }
    for child in &node.borrow().children {
        if let Some(found) = find_node_by_ptr(child, target_ptr) {
            return Some(found);
        }
    }
    None
}

/// Obtiene recursivamente el contenido de texto de un nodo y sus descendientes.
fn get_text_content(node: &Rc<RefCell<html_parser::Node>>) -> String {
    let borrow = node.borrow();
    match &borrow.data {
        NodeData::Text { text } => text.clone(),
        _ => {
            let mut combined = String::new();
            for child in &borrow.children {
                combined.push_str(&get_text_content(child));
            }
            combined
        }
    }
}

/// Función auxiliar pública que permite evaluar un script en string de manera simple (con un DOMTree vacío).
pub fn evaluate_js(script: &str) -> Result<JsEvaluationResult, String> {
    let dummy_tree = html_parser::DOMTree::parse("");
    let engine = JsEngine::new(dummy_tree)?;
    Ok(engine.evaluate(script))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_js_evaluation_with_logs() {
        let dummy_tree = html_parser::DOMTree::parse("");
        let engine = JsEngine::new(dummy_tree).unwrap();
        
        let result = engine.evaluate(r#"
            console.log("Hello", "World!");
            console.warn("Watch out!");
            console.error("Oops!");
            let x = 10 + 20;
            x;
        "#);

        assert_eq!(result.result, "30");
        assert_eq!(result.error, None);
        assert_eq!(result.logs.len(), 3);
        assert_eq!(result.logs[0], "Hello World!");
        assert_eq!(result.logs[1], "[WARN] Watch out!");
        assert_eq!(result.logs[2], "[ERROR] Oops!");
    }

    #[test]
    fn test_js_error_handling() {
        let dummy_tree = html_parser::DOMTree::parse("");
        let engine = JsEngine::new(dummy_tree).unwrap();
        let result = engine.evaluate("nonexistent_variable;");
        assert!(result.error.is_some());
        assert_eq!(result.result, "");
    }

    #[test]
    fn test_evaluate_js_helper() {
        let result = evaluate_js("console.log('Test helper'); 42").unwrap();
        assert_eq!(result.result, "42");
        assert_eq!(result.logs[0], "Test helper");
    }

    #[test]
    fn test_exposed_rust_functions() {
        let dummy_tree = html_parser::DOMTree::parse("");
        let engine = JsEngine::new(dummy_tree).unwrap();
        
        let result = engine.evaluate(r#"
            let sum = add_rust(15, 25);
            let greeting = greet_rust("Carlos");
            console.log(greeting, "Sum is", sum);
            sum;
        "#);

        assert_eq!(result.result, "40");
        assert_eq!(result.error, None);
        assert_eq!(result.logs.len(), 1);
        assert_eq!(result.logs[0], "Hello, Carlos! (from Rust) Sum is 40");
    }

    #[test]
    fn test_document_get_element_by_id() {
        // Construir un mini DOM con un nodo que tiene id="target-div"
        let root = html_parser::Node::new(NodeData::Document);
        
        let mut attr_map = std::collections::HashMap::new();
        attr_map.insert("id".to_string(), "target-div".to_string());
        attr_map.insert("class".to_string(), "box".to_string());
        
        let div = html_parser::Node::new(NodeData::Element {
            name: "div".to_string(),
            attributes: attr_map,
        });
        
        let text = html_parser::Node::new(NodeData::Text {
            text: "Hello DOM from JS!".to_string(),
        });
        
        div.borrow_mut().children.push(text);
        root.borrow_mut().children.push(div);
        
        let dom_tree = html_parser::DOMTree {
            root,
            dirty: Rc::new(RefCell::new(false)),
        };
        let engine = JsEngine::new(dom_tree).unwrap();
        let result = engine.evaluate(r#"
            let el = document.getElementById("target-div");
            if (el) {
                console.log("Found element with tag:", el.tagName);
                console.log("Content:", el.textContent);
                console.log("Class attribute:", el.attributes.class);
                el.textContent;
            } else {
                "not found";
            }
        "#);
        
        assert_eq!(result.error, None);
        assert_eq!(result.result, "Hello DOM from JS!");
        assert_eq!(result.logs.len(), 3);
        assert_eq!(result.logs[0], "Found element with tag: div");
        assert_eq!(result.logs[1], "Content: Hello DOM from JS!");
        assert_eq!(result.logs[2], "Class attribute: box");
    }

    #[test]
    fn test_modify_dom_properties_from_js() {
        let root = html_parser::Node::new(NodeData::Document);
        let mut attr_map = std::collections::HashMap::new();
        attr_map.insert("id".to_string(), "box".to_string());
        attr_map.insert("style".to_string(), "background-color: blue;".to_string());
        
        let div = html_parser::Node::new(NodeData::Element {
            name: "div".to_string(),
            attributes: attr_map,
        });
        let text = html_parser::Node::new(NodeData::Text {
            text: "Original Text".to_string(),
        });
        div.borrow_mut().children.push(text);
        root.borrow_mut().children.push(div);
        
        let dom_tree = html_parser::DOMTree {
            root,
            dirty: Rc::new(RefCell::new(false)),
        };
        
        let engine = JsEngine::new(dom_tree.clone()).unwrap();
        
        // El árbol comienza no sucio
        assert!(!engine.is_dirty());
        
        let result = engine.evaluate(r#"
            let el = document.getElementById("box");
            if (el) {
                console.log("Old bg:", el.style.backgroundColor);
                el.style.backgroundColor = "red";
                el.textContent = "New Text Content";
                console.log("New bg:", el.style.backgroundColor);
                console.log("New content:", el.textContent);
            }
        "#);
        
        assert_eq!(result.error, None);
        assert!(engine.is_dirty());
        
        // Verificar que los cambios se reflejan en el DOMTree de Rust
        let div_node = dom_tree.root.borrow().children[0].clone();
        let div_borrow = div_node.borrow();
        if let NodeData::Element { attributes, .. } = &div_borrow.data {
            let style = attributes.get("style").unwrap();
            assert!(style.contains("background-color: red"));
        } else {
            panic!("Expected element");
        }
        
        let text_content = get_text_content(&div_node);
        assert_eq!(text_content, "New Text Content");
    }

    #[test]
    fn test_fetch_promise() {
        use std::sync::Mutex;
        let root = html_parser::Node::new(NodeData::Document);
        let dom_tree = html_parser::DOMTree {
            root,
            dirty: Rc::new(RefCell::new(false)),
        };

        let fetch_called = Arc::new(Mutex::new(false));
        let fetch_called_clone = Arc::clone(&fetch_called);

        let engine = JsEngine::new_with_fetch(dom_tree, move |id, url| {
            assert_eq!(url, "https://example.com/api");
            *fetch_called_clone.lock().unwrap() = true;
            assert_eq!(id, 0);
        }).unwrap();

        let result = engine.evaluate(r#"
            fetch("https://example.com/api").then(data => {
                console.log("Promise resolved with:", data);
            }).catch(err => {
                console.log("Promise rejected with:", err);
            });
            "Initiated"
        "#);

        assert_eq!(result.error, None);
        assert!(*fetch_called.lock().unwrap());

        // Resolve fetch
        engine.resolve_fetch(0, true, "Mock API Response");

        let logs = engine.get_logs();
        assert!(logs.iter().any(|log| log.contains("Promise resolved with: Mock API Response")), "Logs: {:?}", logs);
    }

    #[test]
    fn test_js_panic_capturing() {
        let dummy_tree = html_parser::DOMTree::parse("");
        let engine = JsEngine::new(dummy_tree).unwrap();
        let result = engine.evaluate("panic_rust();");
        assert!(result.error.is_some());
        let err_msg = result.error.unwrap();
        assert!(err_msg.contains("Intentional Rust panic inside JS context"), "Error: {}", err_msg);
    }

    #[test]
    fn test_element_add_event_listener() {
        let root = html_parser::Node::new(NodeData::Document);
        let mut attr_map = std::collections::HashMap::new();
        attr_map.insert("id".to_string(), "btn".to_string());
        let button = html_parser::Node::new(NodeData::Element {
            name: "button".to_string(),
            attributes: attr_map,
        });
        root.borrow_mut().children.push(button.clone());
        
        let dom_tree = html_parser::DOMTree {
            root,
            dirty: Rc::new(RefCell::new(false)),
        };
        
        let engine = JsEngine::new(dom_tree.clone()).unwrap();
        
        let result = engine.evaluate(r#"
            let el = document.getElementById("btn");
            if (el) {
                el.addEventListener("click", () => {
                    console.log("Button clicked!");
                });
                "listener added"
            } else {
                "not found"
            }
        "#);
        
        assert_eq!(result.error, None);
        assert_eq!(result.result, "listener added");
        
        // Verificar en Rust que el event listener se guardó en el nodo
        let button_node = dom_tree.root.borrow().children[0].clone();
        {
            let btn_borrow = button_node.borrow();
            let listeners = btn_borrow.event_listeners.0.get("click");
            assert!(listeners.is_some());
            let vec_listeners = listeners.unwrap();
            assert_eq!(vec_listeners.len(), 1);
        }

        // Limpiar los listeners antes de que el engine se destruya para evitar fallos de GC en QuickJS
        button_node.borrow_mut().event_listeners.0.clear();
    }

    #[test]
    fn test_trigger_click_and_bubbling() {
        let root = html_parser::Node::new(NodeData::Document);
        
        let body = html_parser::Node::new(NodeData::Element {
            name: "body".to_string(),
            attributes: {
                let mut m = std::collections::HashMap::new();
                m.insert("id".to_string(), "my-body".to_string());
                m
            },
        });
        
        let button = html_parser::Node::new(NodeData::Element {
            name: "button".to_string(),
            attributes: {
                let mut m = std::collections::HashMap::new();
                m.insert("id".to_string(), "my-btn".to_string());
                m
            },
        });
        
        // Vincular padres
        body.borrow_mut().parent = Some(Rc::downgrade(&root));
        button.borrow_mut().parent = Some(Rc::downgrade(&body));
        
        body.borrow_mut().children.push(button.clone());
        root.borrow_mut().children.push(body.clone());
        
        let dom_tree = html_parser::DOMTree {
            root,
            dirty: Rc::new(RefCell::new(false)),
        };
        
        let engine = JsEngine::new(dom_tree.clone()).unwrap();
        
        let result = engine.evaluate(r#"
            let btn = document.getElementById("my-btn");
            let body = document.getElementById("my-body");
            
            globalThis.clicks_received = [];
            
            if (btn && body) {
                btn.addEventListener("click", (e) => {
                    globalThis.clicks_received.push("button clicked: x=" + e.x + ", y=" + e.y);
                });
                body.addEventListener("click", (e) => {
                    globalThis.clicks_received.push("body clicked: x=" + e.x + ", y=" + e.y);
                });
                "listeners registered"
            } else {
                "failed registration"
            }
        "#);
        
        assert_eq!(result.error, None);
        assert_eq!(result.result, "listeners registered");
        
        // Disparamos el click en el botón en Rust
        let button_ptr = Rc::as_ptr(&button) as usize;
        engine.trigger_click(button_ptr, 42.0, 100.0).unwrap();
        
        // Comprobar que ambos callbacks se ejecutaron en orden (bubbling: button -> body)
        let check_res = engine.evaluate("globalThis.clicks_received.join(' | ')");
        assert_eq!(check_res.error, None);
        assert_eq!(check_res.result, "button clicked: x=42, y=100 | body clicked: x=42, y=100");
        
        // Limpiamos los listeners para evitar GC crash
        button.borrow_mut().event_listeners.0.clear();
        body.borrow_mut().event_listeners.0.clear();
    }
}
