use std::rc::Rc;
use std::cell::RefCell;
use std::collections::HashMap;
use html_parser::{Node, NodeData};
use crate::css_parser::Rule;

/// Nodo del Árbol de Estilos (StyleTree).
///
/// Cada nodo contiene una referencia al nodo del DOM correspondiente,
/// un mapa con las propiedades CSS calculadas finales y sus nodos hijos.
#[derive(Debug)]
pub struct StyledNode {
    /// Referencia al nodo DOM original.
    pub node: Rc<RefCell<Node>>,
    /// Propiedades de estilo calculadas finales (resolviendo cascada e herencia).
    pub specified_values: HashMap<String, String>,
    /// Hijos en la jerarquía del árbol de estilos.
    pub children: Vec<Rc<RefCell<StyledNode>>>,
}

impl StyledNode {
    /// Crea un nuevo nodo de estilo asignado a un nodo del DOM.
    pub fn new(node: Rc<RefCell<Node>>, specified_values: HashMap<String, String>) -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(StyledNode {
            node,
            specified_values,
            children: Vec::new(),
        }))
    }
}

/// Representa el árbol final de estilos calculados (StyleTree).
#[derive(Debug)]
pub struct StyleTree {
    pub root: Rc<RefCell<StyledNode>>,
}

impl StyleTree {
    /// Construye un `StyleTree` a partir de un DOMTree y una lista de reglas CSS.
    pub fn build(dom_root: Rc<RefCell<Node>>, rules: &[Rule]) -> Self {
        let root = Self::build_node(dom_root, rules, None);
        StyleTree { root }
    }

    /// Método recursivo interno para construir y resolver los estilos de cada nodo.
    fn build_node(
        dom_node: Rc<RefCell<Node>>,
        rules: &[Rule],
        parent_styled: Option<&Rc<RefCell<StyledNode>>>,
    ) -> Rc<RefCell<StyledNode>> {
        let mut specified_values = HashMap::new();
        let dom_borrow = dom_node.borrow();

        // 1. Si es un Elemento HTML, se resuelven las reglas CSS aplicables en cascada
        if let NodeData::Element { attributes, .. } = &dom_borrow.data {
            for rule in rules {
                if matches_rule(&dom_borrow.data, rule) {
                    for decl in &rule.declarations {
                        // Las reglas posteriores sobrescriben a las anteriores (Cascada básica)
                        specified_values.insert(decl.property.to_string(), decl.value.to_string());
                    }
                }
            }

            // 1.5. Soporte para estilos inline en el atributo "style"
            if let Some(style_attr) = attributes.get("style") {
                // Parsear declaraciones simples como: background-color: red; color: blue;
                for part in style_attr.split(';') {
                    let part = part.trim();
                    if part.is_empty() {
                        continue;
                    }
                    if let Some(colon_idx) = part.find(':') {
                        let prop = part[..colon_idx].trim().to_string();
                        let val = part[colon_idx + 1..].trim().to_string();
                        specified_values.insert(prop, val);
                    }
                }
            }
        }

        // 2. Herencia: Si no tiene un estilo local definido, hereda las propiedades heredables del nodo padre
        if let Some(parent) = parent_styled {
            let parent_borrow = parent.borrow();
            for (prop, val) in &parent_borrow.specified_values {
                if is_inheritable(prop) && !specified_values.contains_key(prop) {
                    specified_values.insert(prop.clone(), val.clone());
                }
            }
        }

        // 3. Crear el nodo de estilos
        let styled_node = StyledNode::new(Rc::clone(&dom_node), specified_values);

        // 4. Procesar recursivamente los hijos
        for child in &dom_borrow.children {
            let styled_child = Self::build_node(Rc::clone(child), rules, Some(&styled_node));
            styled_node.borrow_mut().children.push(styled_child);
        }

        styled_node
    }

    /// Imprime el árbol de estilos mostrando los estilos resueltos para cada nodo.
    pub fn print(&self) {
        Self::print_node(&self.root, 0);
    }

    fn print_node(node: &Rc<RefCell<StyledNode>>, depth: usize) {
        let indent = "  ".repeat(depth);
        let node_borrow = node.borrow();
        let dom_borrow = node_borrow.node.borrow();

        match &dom_borrow.data {
            NodeData::Document => {
                println!("{}#document", indent);
            }
            NodeData::Element { name, .. } => {
                let mut styles: Vec<String> = node_borrow.specified_values.iter()
                    .map(|(k, v)| format!("{}: {}", k, v))
                    .collect();
                styles.sort(); // Ordenar para que la salida de pruebas sea determinista
                let styles_str = if styles.is_empty() {
                    "".to_string()
                } else {
                    format!(" style={{{}}}", styles.join("; "))
                };
                println!("{}<{}{}>", indent, name, styles_str);
            }
            NodeData::Text { text } => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    let mut styles: Vec<String> = node_borrow.specified_values.iter()
                        .map(|(k, v)| format!("{}: {}", k, v))
                        .collect();
                    styles.sort();
                    let styles_str = if styles.is_empty() {
                        "".to_string()
                    } else {
                        format!(" style={{{}}}", styles.join("; "))
                    };
                    println!("{}\"#text: {}\"{}", indent, trimmed, styles_str);
                }
            }
            NodeData::Comment { text } => {
                println!("{}<!--{}-->", indent, text);
            }
        }

        for child in &node_borrow.children {
            Self::print_node(child, depth + 1);
        }
    }
}

/// Determina si un nodo de tipo Elemento coincide con el selector CSS (etiqueta, ID o clase).
fn matches_rule(node_data: &NodeData, rule: &Rule) -> bool {
    if let NodeData::Element { name, attributes } = node_data {
        let selector = &rule.selector.tag_name;
        if selector.starts_with('#') {
            if let Some(id_val) = attributes.get("id") {
                return id_val == &selector[1..];
            }
            false
        } else if selector.starts_with('.') {
            if let Some(class_val) = attributes.get("class") {
                return class_val.split_whitespace().any(|cls| cls == &selector[1..]);
            }
            false
        } else {
            name.to_lowercase() == selector.to_lowercase()
        }
    } else {
        false
    }
}

/// Especifica qué propiedades CSS son heredables de padres a hijos.
fn is_inheritable(property: &str) -> bool {
    match property {
        "color" | "font-family" | "font-size" | "line-height" | "text-align" | "visibility" => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use html_parser::DOMTree;
    use crate::css_parser::parse_css;

    #[test]
    fn test_style_resolution_and_inheritance() {
        let html = "<html><body><h1>Hola</h1><p>Mundo</p></body></html>";
        let dom = DOMTree::parse(html);

        let css = "
            body {
                color: blue;
                font-size: 16px;
                width: 100%;
            }
            h1 {
                color: red;
            }
        ";
        let rules = parse_css(css);

        let style_tree = StyleTree::build(dom.root, &rules);

        // 1. h1 debe tener color: red (sobreescribe la herencia de body), y heredar font-size: 16px. No debe tener width: 100%.
        let html_styled = &style_tree.root.borrow().children[0];
        let body_styled = &html_styled.borrow().children[0];
        let h1_styled = &body_styled.borrow().children[0];
        let p_styled = &body_styled.borrow().children[1];

        // Validar body
        let body_styles = &body_styled.borrow().specified_values;
        assert_eq!(body_styles.get("color").unwrap(), "blue");
        assert_eq!(body_styles.get("font-size").unwrap(), "16px");
        assert_eq!(body_styles.get("width").unwrap(), "100%");

        // Validar h1 (color sobrescrito, font-size heredado, width NO heredado)
        let h1_styles = &h1_styled.borrow().specified_values;
        assert_eq!(h1_styles.get("color").unwrap(), "red");
        assert_eq!(h1_styles.get("font-size").unwrap(), "16px");
        assert!(!h1_styles.contains_key("width"));

        // Validar p (color heredado, font-size heredado, width NO heredado)
        let p_styles = &p_styled.borrow().specified_values;
        assert_eq!(p_styles.get("color").unwrap(), "blue");
        assert_eq!(p_styles.get("font-size").unwrap(), "16px");
        assert!(!p_styles.contains_key("width"));

        // Imprimir árbol para validación visual
        style_tree.print();
    }
}
