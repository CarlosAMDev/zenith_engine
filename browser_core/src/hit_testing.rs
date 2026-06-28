use std::rc::Rc;
use std::cell::RefCell;
use html_parser::Node;
use crate::layout::{LayoutTree, LayoutNode, Rect};

/// Realiza una prueba de impacto (hit testing) en el `LayoutTree` para encontrar el nodo del DOM
/// más específico que contiene las coordenadas (x, y) de la ventana gráfica.
///
/// Las coordenadas `x` e `y` se reciben como `f64` (el formato típico de eventos en `winit`)
/// y se comparan contra las dimensiones del árbol de layout representadas en `f32`.
pub fn hit_test(tree: &LayoutTree, x: f64, y: f64) -> Option<Rc<RefCell<Node>>> {
    let x_f32 = x as f32;
    let y_f32 = y as f32;
    hit_test_node(&tree.root, x_f32, y_f32)
}

fn hit_test_node(node: &Rc<RefCell<LayoutNode>>, x: f32, y: f32) -> Option<Rc<RefCell<Node>>> {
    let node_borrow = node.borrow();

    // 1. Recorrer los hijos en orden inverso (según el orden de pintura, de arriba a abajo en el eje Z)
    for child in node_borrow.children.iter().rev() {
        if let Some(target_node) = hit_test_node(child, x, y) {
            return Some(target_node);
        }
    }

    // 2. Si ningún hijo contiene el punto, verificar si el nodo actual lo contiene
    if rect_contains(&node_borrow.dimensions, x, y) {
        let styled = node_borrow.styled_node.borrow();
        return Some(Rc::clone(&styled.node));
    }

    None
}

/// Verifica si un punto (x, y) se encuentra dentro de las dimensiones del rectángulo dado.
fn rect_contains(rect: &Rect, x: f32, y: f32) -> bool {
    x >= rect.x && x <= rect.x + rect.width &&
    y >= rect.y && y <= rect.y + rect.height
}

#[cfg(test)]
mod tests {
    use super::*;
    use html_parser::DOMTree;
    use crate::css_parser::parse_css;
    use crate::style::StyleTree;
    use crate::layout::LayoutTree;
    use std::collections::HashMap;

    #[test]
    fn test_hit_testing_basic() {
        let html = "<html><body><div id=\"header\">Header</div><div id=\"content\">Content</div></body></html>";
        let dom = DOMTree::parse(html);
        let css = "
            body { width: 500px; }
            #header { height: 100px; }
            #content { height: 200px; }
        ";
        let rules = parse_css(css);
        let style_tree = StyleTree::build(dom.root, &rules);
        let layout_tree = LayoutTree::build(style_tree.root, 800.0, 600.0);

        // Clic en (100.0, 50.0) -> Debería golpear el nodo relacionado a "header" (o su texto)
        let hit1 = hit_test(&layout_tree, 100.0, 50.0);
        assert!(hit1.is_some());
        let hit_node1 = hit1.unwrap();
        
        let borrow1 = hit_node1.borrow();
        match &borrow1.data {
            html_parser::NodeData::Text { text } => {
                assert_eq!(text.trim(), "Header");
            }
            html_parser::NodeData::Element { name, attributes } => {
                assert_eq!(name, "div");
                assert_eq!(attributes.get("id").unwrap(), "header");
            }
            _ => panic!("Expected header text or element"),
        }

        // Clic en (100.0, 150.0) -> Debería golpear el "content"
        let hit2 = hit_test(&layout_tree, 100.0, 150.0);
        assert!(hit2.is_some());
        let hit_node2 = hit2.unwrap();
        let borrow2 = hit_node2.borrow();
        match &borrow2.data {
            html_parser::NodeData::Text { text } => {
                assert_eq!(text.trim(), "Content");
            }
            html_parser::NodeData::Element { name, attributes } => {
                assert_eq!(name, "div");
                assert_eq!(attributes.get("id").unwrap(), "content");
            }
            _ => panic!("Expected content text or element"),
        }

        // Clic fuera de body (ancho 500) pero dentro de html (ancho 800, alto 300) y viewport, p. ej. en (600.0, 50.0)
        let hit3 = hit_test(&layout_tree, 600.0, 50.0);
        assert!(hit3.is_some());
        let hit_node3 = hit3.unwrap();
        let borrow3 = hit_node3.borrow();
        match &borrow3.data {
            html_parser::NodeData::Element { name, .. } => {
                assert_eq!(name, "html");
            }
            _ => panic!("Expected html node"),
        }

        // Clic por debajo del contenido del layout (alto total 300px), p. ej. en (100.0, 550.0) -> Debería devolver None
        let hit_outside_y = hit_test(&layout_tree, 100.0, 550.0);
        assert!(hit_outside_y.is_none());

        // Clic totalmente fuera del viewport, p. ej. en (-10.0, -10.0) -> Debería devolver None
        let hit_none = hit_test(&layout_tree, -10.0, -10.0);
        assert!(hit_none.is_none());
    }

    #[test]
    fn test_hit_testing_overlapping() {
        use crate::style::StyledNode;
        
        let dom = DOMTree::parse("<div></div>");
        let styled_root = StyledNode::new(dom.root.clone(), HashMap::new());
        let layout_tree = LayoutTree::build(styled_root, 100.0, 100.0);
        
        // Creamos dos nodos hijos artificiales que se superponen.
        let child1 = Rc::new(RefCell::new(LayoutNode::new(StyledNode::new(
            Node::new(html_parser::NodeData::Element { name: "div".to_string(), attributes: {
                let mut m = HashMap::new();
                m.insert("id".to_string(), "child1".to_string());
                m
            }}),
            HashMap::new(),
        ))));
        child1.borrow_mut().dimensions = Rect { x: 10.0, y: 10.0, width: 50.0, height: 50.0 };
        
        let child2 = Rc::new(RefCell::new(LayoutNode::new(StyledNode::new(
            Node::new(html_parser::NodeData::Element { name: "div".to_string(), attributes: {
                let mut m = HashMap::new();
                m.insert("id".to_string(), "child2".to_string());
                m
            }}),
            HashMap::new(),
        ))));
        child2.borrow_mut().dimensions = Rect { x: 20.0, y: 20.0, width: 50.0, height: 50.0 };
        
        // Añadimos los hijos al nodo raíz del layout.
        layout_tree.root.borrow_mut().children.push(child1);
        layout_tree.root.borrow_mut().children.push(child2);
        
        // Clic en (15.0, 15.0) -> Está solo en child1.
        let hit1 = hit_test(&layout_tree, 15.0, 15.0);
        assert!(hit1.is_some());
        let node1 = hit1.unwrap();
        if let html_parser::NodeData::Element { attributes, .. } = &node1.borrow().data {
            assert_eq!(attributes.get("id").unwrap(), "child1");
        } else {
            panic!("Expected child1");
        }
        
        // Clic en (30.0, 30.0) -> Está en ambos (child1 y child2). Debe ganar child2 porque se pintó después (es el último hijo).
        let hit2 = hit_test(&layout_tree, 30.0, 30.0);
        assert!(hit2.is_some());
        let node2 = hit2.unwrap();
        if let html_parser::NodeData::Element { attributes, .. } = &node2.borrow().data {
            assert_eq!(attributes.get("id").unwrap(), "child2");
        } else {
            panic!("Expected child2");
        }
    }
}
