use std::rc::Rc;
use std::cell::RefCell;
use html_parser::NodeData;
use crate::style::StyledNode;

/// Representa una caja rectangular (Box Model) con posición y tamaño en píxeles.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Nodo del Árbol de Layout (LayoutTree).
///
/// Contiene una referencia al nodo de estilo (StyleTree), sus dimensiones
/// calculadas del Box Model y sus nodos hijos.
#[derive(Debug)]
pub struct LayoutNode {
    /// Referencia al nodo de estilo correspondiente.
    pub styled_node: Rc<RefCell<StyledNode>>,
    /// Posición y tamaño geométrico calculados para esta caja.
    pub dimensions: Rect,
    /// Cajas hijas en la jerarquía del layout.
    pub children: Vec<Rc<RefCell<LayoutNode>>>,
}

impl LayoutNode {
    /// Crea un nuevo nodo de layout a partir de un nodo de estilo.
    pub fn new(styled_node: Rc<RefCell<StyledNode>>) -> Self {
        LayoutNode {
            styled_node,
            dimensions: Rect::default(),
            children: Vec::new(),
        }
    }

    /// Calcula recursivamente el layout de bloque (Block Layout) para este nodo y sus hijos.
    pub fn layout(&mut self, _parent_x: f32, _parent_y: f32, parent_width: f32, parent_height: f32) {
        let styled = self.styled_node.borrow();

        // 1. Calcular ancho (Flujo descendente / Top-Down)
        self.dimensions.width = calculate_width(&styled, parent_width);

        let is_text = matches!(styled.node.borrow().data, NodeData::Text { .. });

        if is_text {
            // Los nodos de texto son hojas; su altura se calcula según el tamaño de letra (font-size)
            self.dimensions.height = calculate_text_height(&styled);
        } else {
            // Nodo Elemento o Documento: Apila sus cajas hijas verticalmente (Block Flow)
            let mut current_y = self.dimensions.y;
            let mut total_height = 0.0;

            // Inicializar hijos de layout si aún no se han creado
            if self.children.is_empty() {
                for child_styled in &styled.children {
                    self.children.push(Rc::new(RefCell::new(LayoutNode::new(Rc::clone(child_styled)))));
                }
            }

            for child in &self.children {
                let mut child_borrow = child.borrow_mut();

                // Alinear el hijo horizontalmente con el padre, y colocarlo en el Y actual acumulado
                child_borrow.dimensions.x = self.dimensions.x;
                child_borrow.dimensions.y = current_y;

                // Calcular layout del hijo
                child_borrow.layout(
                    self.dimensions.x,
                    current_y,
                    self.dimensions.width,
                    parent_height,
                );

                let child_height = child_borrow.dimensions.height;
                current_y += child_height;
                total_height += child_height;
            }

            // Si tiene un alto explícito en CSS, usarlo. De lo contrario, colapsar al alto total de los hijos.
            self.dimensions.height = get_explicit_height(&styled, parent_height).unwrap_or(total_height);
        }
    }
}

/// Intenta parsear un valor en píxeles como "100px" o "20.5px".
fn parse_pixel_value(val: &str) -> Option<f32> {
    if val.ends_with("px") {
        val[..val.len() - 2].parse::<f32>().ok()
    } else {
        None
    }
}

/// Intenta parsear un valor porcentual como "100%" o "50%".
fn parse_percent_value(val: &str) -> Option<f32> {
    if val.ends_with('%') {
        val[..val.len() - 1].parse::<f32>().ok().map(|p| p / 100.0)
    } else {
        None
    }
}

/// Calcula el ancho de la caja resolviendo reglas CSS o heredando el del padre.
fn calculate_width(styled_node: &StyledNode, parent_width: f32) -> f32 {
    if let Some(val) = styled_node.specified_values.get("width") {
        if let Some(px) = parse_pixel_value(val) {
            return px;
        }
        if let Some(pct) = parse_percent_value(val) {
            return pct * parent_width;
        }
    }
    parent_width // Por defecto ocupa todo el ancho disponible del padre
}

/// Obtiene el alto explícito si está declarado en CSS.
fn get_explicit_height(styled_node: &StyledNode, parent_height: f32) -> Option<f32> {
    if let Some(val) = styled_node.specified_values.get("height") {
        if let Some(px) = parse_pixel_value(val) {
            return Some(px);
        }
        if let Some(pct) = parse_percent_value(val) {
            return Some(pct * parent_height);
        }
    }
    None
}

/// Calcula la altura estimada para un nodo de texto basándose en su font-size.
fn calculate_text_height(styled_node: &StyledNode) -> f32 {
    let font_size_str = styled_node.specified_values.get("font-size");
    let font_size = font_size_str
        .and_then(|s| parse_pixel_value(s))
        .unwrap_or(16.0); // 16px por defecto

    font_size * 1.2 // Altura de línea estándar estimada (line-height = 1.2)
}

/// Árbol de Layout completo.
#[derive(Debug)]
pub struct LayoutTree {
    pub root: Rc<RefCell<LayoutNode>>,
}

impl LayoutTree {
    /// Construye un `LayoutTree` a partir de un `StyleTree` y un Viewport fijo.
    pub fn build(style_root: Rc<RefCell<StyledNode>>, viewport_width: f32, viewport_height: f32) -> Self {
        let root = Rc::new(RefCell::new(LayoutNode::new(style_root)));

        // Configurar la posición y tamaño inicial del nodo Documento raíz
        root.borrow_mut().dimensions.x = 0.0;
        root.borrow_mut().dimensions.y = 0.0;
        root.borrow_mut().dimensions.width = viewport_width;
        root.borrow_mut().dimensions.height = viewport_height;

        // Iniciar el cálculo recursivo de layout
        root.borrow_mut().layout(0.0, 0.0, viewport_width, viewport_height);

        LayoutTree { root }
    }

    /// Imprime el árbol de layout mostrando las dimensiones y coordenadas de cada caja.
    pub fn print(&self) {
        Self::print_node(&self.root, 0);
    }

    fn print_node(node: &Rc<RefCell<LayoutNode>>, depth: usize) {
        let indent = "  ".repeat(depth);
        let node_borrow = node.borrow();
        let styled_borrow = node_borrow.styled_node.borrow();
        let dom_borrow = styled_borrow.node.borrow();

        let dim = node_borrow.dimensions;
        let dim_str = format!("x={}, y={}, w={}, h={}", dim.x, dim.y, dim.width, dim.height);

        match &dom_borrow.data {
            NodeData::Document => {
                println!("{}#document ({})", indent, dim_str);
            }
            NodeData::Element { name, .. } => {
                println!("{}<{}> ({})", indent, name, dim_str);
            }
            NodeData::Text { text } => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    println!("{}\"#text: {}\" ({})", indent, trimmed, dim_str);
                }
            }
            NodeData::Comment { text } => {
                println!("{}<!--{}--> ({})", indent, text, dim_str);
            }
        }

        for child in &node_borrow.children {
            Self::print_node(child, depth + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use html_parser::DOMTree;
    use crate::css_parser::parse_css;
    use crate::style::StyleTree;

    #[test]
    fn test_block_layout_stacking_and_sizing() {
        let html = "<html><body><div>Header</div><div>Content</div></body></html>";
        let dom = DOMTree::parse(html);

        let css = "
            body {
                width: 500px;
            }
            div {
                height: 100px;
            }
        ";
        let rules = parse_css(css);
        let style_tree = StyleTree::build(dom.root, &rules);

        // Construir layout para un viewport de 800x600
        let layout_tree = LayoutTree::build(style_tree.root, 800.0, 600.0);

        let html_layout = &layout_tree.root.borrow().children[0];
        let body_layout = &html_layout.borrow().children[0];
        let header_layout = &body_layout.borrow().children[0];
        let content_layout = &body_layout.borrow().children[1];

        // Validar raíz y html (deben tomar el ancho del viewport de 800)
        assert_eq!(layout_tree.root.borrow().dimensions.width, 800.0);
        assert_eq!(html_layout.borrow().dimensions.width, 800.0);

        // Validar body (ancho explícito de 500px, x=0)
        assert_eq!(body_layout.borrow().dimensions.width, 500.0);
        assert_eq!(body_layout.borrow().dimensions.x, 0.0);
        assert_eq!(body_layout.borrow().dimensions.y, 0.0);

        // Validar header (ancho hereda del body = 500px, alto explícito 100px, y=0)
        assert_eq!(header_layout.borrow().dimensions.width, 500.0);
        assert_eq!(header_layout.borrow().dimensions.height, 100.0);
        assert_eq!(header_layout.borrow().dimensions.x, 0.0);
        assert_eq!(header_layout.borrow().dimensions.y, 0.0);

        // Validar content (ancho=500px, alto=100px, debe apilarse en y = 100.0)
        assert_eq!(content_layout.borrow().dimensions.width, 500.0);
        assert_eq!(content_layout.borrow().dimensions.height, 100.0);
        assert_eq!(content_layout.borrow().dimensions.x, 0.0);
        assert_eq!(content_layout.borrow().dimensions.y, 100.0);

        // Validar altura de body (debe colapsar a la suma de sus hijos: 100 + 100 = 200)
        assert_eq!(body_layout.borrow().dimensions.height, 200.0);

        // Imprimir árbol de layout para depuración visual
        layout_tree.print();
    }
}
