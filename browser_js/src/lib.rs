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

/// Motor de JavaScript seguro basado en QuickJS.
pub struct JsEngine {
    _runtime: Runtime,
    context: Context,
    logs: Arc<Mutex<Vec<String>>>,
    pub dom_tree: html_parser::DOMTree,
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
        let runtime = Runtime::new().map_err(|e| e.to_string())?;
        
        // Configuración de límites de seguridad:
        // Límite de memoria: 16 MB para evitar ataques de denegación de servicio por memoria (DoS).
        runtime.set_memory_limit(16 * 1024 * 1024);
        // Límite de tamaño de pila: 512 KB para evitar desbordamientos de pila.
        runtime.set_max_stack_size(512 * 1024);

        let context = Context::full(&runtime).map_err(|e| e.to_string())?;
        let logs = Arc::new(Mutex::new(Vec::new()));

        let on_fetch_arc = Arc::new(on_fetch);

        // Registrar console.log en el contexto global y funciones nativas de Rust
        let logs_clone = Arc::clone(&logs);
        let dom_tree_clone = dom_tree.clone();
        context.with(|ctx| {
            let globals = ctx.globals();
            let console = Object::new(ctx.clone()).unwrap();

            // Binding para console.log (redirige a la terminal de Rust vía stdout)
            let log_fn_logs = Arc::clone(&logs_clone);
            let log_fn = Function::new(ctx.clone(), move |args: Rest<Coerced<String>>| {
                let msg = args
                    .0
                    .into_iter()
                    .map(|coerced| coerced.0)
                    .collect::<Vec<String>>()
                    .join(" ");
                
                // Redirige de forma segura al output estándar (stdout) de la terminal de Rust
                println!("{}", msg);

                if let Ok(mut l) = log_fn_logs.lock() {
                    l.push(msg);
                }
            })
            .unwrap();

            // Binding para console.info (redirige a la terminal de Rust vía stdout)
            let info_fn_logs = Arc::clone(&logs_clone);
            let info_fn = Function::new(ctx.clone(), move |args: Rest<Coerced<String>>| {
                let msg = args
                    .0
                    .into_iter()
                    .map(|coerced| coerced.0)
                    .collect::<Vec<String>>()
                    .join(" ");

                // Redirige al output estándar (stdout) de la terminal de Rust
                println!("{}", msg);

                if let Ok(mut l) = info_fn_logs.lock() {
                    l.push(msg);
                }
            })
            .unwrap();

            // Binding para console.warn (redirige a la terminal de Rust vía stderr)
            let warn_fn_logs = Arc::clone(&logs_clone);
            let warn_fn = Function::new(ctx.clone(), move |args: Rest<Coerced<String>>| {
                let msg = format!(
                    "[WARN] {}",
                    args.0
                        .into_iter()
                        .map(|coerced| coerced.0)
                        .collect::<Vec<String>>()
                        .join(" ")
                );

                // Redirige al output de error estándar (stderr)
                eprintln!("{}", msg);

                if let Ok(mut l) = warn_fn_logs.lock() {
                    l.push(msg);
                }
            })
            .unwrap();

            // Binding para console.error (redirige a la terminal de Rust vía stderr)
            let error_fn_logs = Arc::clone(&logs_clone);
            let error_fn = Function::new(ctx.clone(), move |args: Rest<Coerced<String>>| {
                let msg = format!(
                    "[ERROR] {}",
                    args.0
                        .into_iter()
                        .map(|coerced| coerced.0)
                        .collect::<Vec<String>>()
                        .join(" ")
                );

                // Redirige al output de error estándar (stderr)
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

            // Exponer funciones nativas de Rust en el entorno de JavaScript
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

            // Exponer objeto global `document` con `getElementById`
            let document = Object::new(ctx.clone()).unwrap();
            let get_element_by_id = create_get_element_by_id(ctx.clone(), dom_tree_clone.clone()).unwrap();
            document.set("getElementById", get_element_by_id).unwrap();
            globals.set("document", document).unwrap();

            // Exponer la función privada _rust_fetch
            let on_fetch_clone = Arc::clone(&on_fetch_arc);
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

        Ok(Self {
            _runtime: runtime,
            context,
            logs,
            dom_tree,
        })
    }

    /// Evalúa un script de JS en el contexto y retorna el resultado detallado.
    pub fn evaluate(&self, script: &str) -> JsEvaluationResult {
        // Limpiar logs anteriores antes de la evaluación
        if let Ok(mut l) = self.logs.lock() {
            l.clear();
        }

        let eval_result = self.context.with(|ctx| {
            ctx.eval::<rquickjs::Value, _>(script)
                .map(|val| {
                    if val.is_null() {
                        "null".to_string()
                    } else if val.is_undefined() {
                        "undefined".to_string()
                    } else {
                        // Coercionar el resultado final de la evaluación a String
                        val.get::<Coerced<String>>()
                            .map(|coerced| coerced.0)
                            .unwrap_or_else(|_| "Representation Error".to_string())
                    }
                })
        });

        let logs = self.get_logs();

        match eval_result {
            Ok(result) => JsEvaluationResult {
                result,
                logs,
                error: None,
            },
            Err(e) => JsEvaluationResult {
                result: String::new(),
                logs,
                error: Some(e.to_string()),
            },
        }
    }

    /// Resuelve una promesa de fetch pendiente en el contexto de JS.
    pub fn resolve_fetch(&self, id: usize, success: bool, data: &str) {
        self.context.with(|ctx| {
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
        
        // Ejecutar microtareas pendientes (como los callbacks de promesas .then/.catch)
        while let Ok(true) = self._runtime.execute_pending_job() {}
    }

    /// Ejecuta de forma explícita las tareas pendientes en la cola de trabajos de QuickJS.
    pub fn execute_pending_jobs(&self) {
        while let Ok(true) = self._runtime.execute_pending_job() {}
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
}
