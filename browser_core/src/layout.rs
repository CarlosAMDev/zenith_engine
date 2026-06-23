use std::rc::Rc;
use std::cell::RefCell;
use std::sync::OnceLock;
use html_parser::NodeData;
use crate::style::StyledNode;

/// Obtiene la tipografía global para calcular métricas de texto con Fontdue.
pub fn get_layout_font() -> &'static fontdue::Font {
    static LAYOUT_FONT: OnceLock<fontdue::Font> = OnceLock::new();
    LAYOUT_FONT.get_or_init(|| {
        let font_bytes = load_system_font().unwrap_or_else(|_| {
            panic!("Error crítico: No se encontró ninguna fuente TTF en /usr/share/fonts.");
        });
        fontdue::Font::from_bytes(font_bytes, fontdue::FontSettings::default()).unwrap()
    })
}

/// Busca recursivamente y carga un archivo TTF/OTF de tipografía en sistemas Linux.
fn load_system_font() -> Result<Vec<u8>, std::io::Error> {
    let common_paths = [
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
    ];

    for path in &common_paths {
        if std::path::Path::new(path).exists() {
            return std::fs::read(path);
        }
    }

    fn find_ttf(dir: &std::path::Path) -> Option<std::path::PathBuf> {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if let Some(p) = find_ttf(&path) {
                        return Some(p);
                    }
                } else if path.extension().map_or(false, |ext| ext == "ttf") {
                    return Some(path);
                }
            }
        }
        None
    }

    if let Some(font_path) = find_ttf(std::path::Path::new("/usr/share/fonts")) {
        return std::fs::read(font_path);
    }

    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "No system TTF fonts found",
    ))
}

/// Representa una caja rectangular (Box Model) con posición y tamaño en píxeles.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Tipo de contexto de formato (Formatting Context).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormattingContext {
    Block,
    Inline,
}

/// Determina si un nodo de estilo representa un elemento inline o nodo de texto.
pub fn is_inline(styled: &StyledNode) -> bool {
    let borrow = styled.node.borrow();
    match &borrow.data {
        NodeData::Text { .. } => true,
        NodeData::Element { name, .. } => {
            if let Some(display) = styled.specified_values.get("display") {
                display == "inline"
            } else {
                name == "span" || name == "a" || name == "strong" || name == "em" || name == "i" || name == "b"
            }
        }
        _ => false,
    }
}

/// Calcula el ancho de texto utilizando Fontdue.
pub fn calculate_text_width(styled_node: &StyledNode, text: &str) -> f32 {
    let font = get_layout_font();
    let font_size_str = styled_node.specified_values.get("font-size");
    let font_size = font_size_str
        .and_then(|s| parse_pixel_value(s))
        .unwrap_or(16.0); // 16px por defecto
    let mut width = 0.0f32;
    for c in text.chars() {
        width += font.metrics(c, font_size).advance_width;
    }
    width
}

/// Nodo del Árbol de Layout (LayoutTree).
///
/// Contiene una referencia al nodo de estilo (StyleTree), sus dimensiones
/// calculadas del Box Model, sus nodos hijos, el contexto de formato correspondiente
/// y un posible texto modificado (envoltura de línea).
#[derive(Debug)]
pub struct LayoutNode {
    /// Referencia al nodo de estilo correspondiente.
    pub styled_node: Rc<RefCell<StyledNode>>,
    /// Posición y tamaño geométrico calculados para esta caja.
    pub dimensions: Rect,
    /// Cajas hijas en la jerarquía del layout.
    pub children: Vec<Rc<RefCell<LayoutNode>>>,
    /// El contexto de formato que este nodo establece o al que pertenece.
    pub formatting_context: FormattingContext,
    /// Texto asignado a esta sub-caja (Line Box) si se ha dividido.
    pub text_override: Option<String>,
}

impl LayoutNode {
    /// Crea un nuevo nodo de layout a partir de un nodo de estilo.
    pub fn new(styled_node: Rc<RefCell<StyledNode>>) -> Self {
        let fc = if is_inline(&styled_node.borrow()) {
            FormattingContext::Inline
        } else {
            FormattingContext::Block
        };
        LayoutNode {
            styled_node,
            dimensions: Rect::default(),
            children: Vec::new(),
            formatting_context: fc,
            text_override: None,
        }
    }

    /// Crea un nuevo nodo de layout con texto personalizado.
    pub fn new_with_text(styled_node: Rc<RefCell<StyledNode>>, text: String) -> Self {
        let mut node = Self::new(styled_node);
        node.text_override = Some(text);
        node
    }

    /// Calcula recursivamente el layout (Block o Inline) para este nodo y sus hijos.
    pub fn layout(&mut self, _parent_x: f32, _parent_y: f32, parent_width: f32, parent_height: f32) {
        let styled = self.styled_node.borrow();

        let is_text = matches!(styled.node.borrow().data, NodeData::Text { .. });

        if is_text {
            let text = match &styled.node.borrow().data {
                NodeData::Text { text } => text.clone(),
                _ => String::new(),
            };
            
            if self.children.is_empty() {
                let font_size_str = styled.specified_values.get("font-size");
                let font_size = font_size_str
                    .and_then(|s| parse_pixel_value(s))
                    .unwrap_or(16.0); // 16px por defecto
                
                let display_text = self.text_override.as_ref().unwrap_or(&text);
                self.dimensions.width = calculate_text_width(&styled, display_text);
                self.dimensions.height = font_size * 1.2;
            } else {
                let mut max_w = 0.0f32;
                let mut total_h = 0.0f32;
                for child in &self.children {
                    let child_borrow = child.borrow();
                    max_w = max_w.max(child_borrow.dimensions.width);
                    total_h += child_borrow.dimensions.height;
                }
                self.dimensions.width = max_w;
                self.dimensions.height = total_h;
            }
        } else {
            // Elemento o Documento:
            self.dimensions.width = calculate_width(&styled, parent_width);

            // Inicializar hijos de layout si aún no se han creado
            if self.children.is_empty() {
                for child_styled in &styled.children {
                    self.children.push(Rc::new(RefCell::new(LayoutNode::new(Rc::clone(child_styled)))));
                }
            }

            let mut current_x = self.dimensions.x;
            let mut current_y = self.dimensions.y;
            let mut line_height: f32 = 0.0;
            let mut total_height: f32 = 0.0;
            let mut max_line_width: f32 = 0.0;

            for child in &self.children {
                let mut child_borrow = child.borrow_mut();
                let child_is_inline = {
                    let child_styled = child_borrow.styled_node.borrow();
                    is_inline(&child_styled)
                };
                let is_child_text = {
                    let child_styled = child_borrow.styled_node.borrow();
                    matches!(child_styled.node.borrow().data, NodeData::Text { .. })
                };

                if child_is_inline {
                    if is_child_text {
                        let text = {
                            let child_styled = child_borrow.styled_node.borrow();
                            match &child_styled.node.borrow().data {
                                NodeData::Text { text } => text.clone(),
                                _ => String::new(),
                            }
                        };
                        let font = get_layout_font();
                        let font_size = {
                            let child_styled = child_borrow.styled_node.borrow();
                            let font_size_str = child_styled.specified_values.get("font-size");
                            font_size_str
                                .and_then(|s| parse_pixel_value(s))
                                .unwrap_or(16.0)
                        };

                        let avail_width = self.dimensions.width - (current_x - self.dimensions.x);
                        let wrapped = wrap_text(&text, font, font_size, avail_width, self.dimensions.width);

                        child_borrow.children.clear();
                        let mut first = true;
                        
                        if wrapped.is_empty() {
                            let line_node = Rc::new(RefCell::new(LayoutNode::new_with_text(Rc::clone(&child_borrow.styled_node), String::new())));
                            {
                                let mut line_borrow = line_node.borrow_mut();
                                line_borrow.dimensions.x = current_x;
                                line_borrow.dimensions.y = current_y;
                                line_borrow.dimensions.width = 0.0;
                                line_borrow.dimensions.height = font_size * 1.2;
                                line_height = line_height.max(line_borrow.dimensions.height);
                            }
                            child_borrow.children.push(line_node);
                        } else {
                            for (line_text, line_width) in wrapped {
                                let line_node = Rc::new(RefCell::new(LayoutNode::new_with_text(Rc::clone(&child_borrow.styled_node), line_text)));
                                {
                                    let mut line_borrow = line_node.borrow_mut();
                                    if first {
                                        line_borrow.dimensions.x = current_x;
                                        line_borrow.dimensions.y = current_y;
                                        first = false;
                                    } else {
                                        max_line_width = max_line_width.max(current_x - self.dimensions.x);

                                        current_x = self.dimensions.x;
                                        current_y += line_height;
                                        total_height += line_height;
                                        line_height = 0.0;

                                        line_borrow.dimensions.x = current_x;
                                        line_borrow.dimensions.y = current_y;
                                    }
                                    line_borrow.dimensions.width = line_width;
                                    line_borrow.dimensions.height = font_size * 1.2;

                                    current_x += line_width;
                                    line_height = line_height.max(line_borrow.dimensions.height);
                                }
                                child_borrow.children.push(line_node);
                            }
                        }

                        // Calcular el bounding box de este nodo de texto envuelto
                        let mut max_w = 0.0f32;
                        let mut child_total_h = 0.0f32;
                        for line in &child_borrow.children {
                            let line_b = line.borrow();
                            max_w = max_w.max(line_b.dimensions.width);
                            child_total_h += line_b.dimensions.height;
                        }
                        child_borrow.dimensions.width = max_w;
                        child_borrow.dimensions.height = child_total_h;
                    } else {
                        // Elemento inline general (como <span>)
                        child_borrow.dimensions.x = current_x;
                        child_borrow.dimensions.y = current_y;

                        let avail_width = self.dimensions.width - (current_x - self.dimensions.x);

                        child_borrow.layout(
                            current_x,
                            current_y,
                            avail_width,
                            parent_height,
                        );

                        if current_x > self.dimensions.x && current_x + child_borrow.dimensions.width > self.dimensions.x + self.dimensions.width {
                            max_line_width = max_line_width.max(current_x - self.dimensions.x);

                            current_x = self.dimensions.x;
                            current_y += line_height;
                            total_height += line_height;
                            line_height = 0.0;

                            child_borrow.dimensions.x = current_x;
                            child_borrow.dimensions.y = current_y;
                            child_borrow.layout(
                                current_x,
                                current_y,
                                self.dimensions.width,
                                parent_height,
                            );
                        }

                        current_x += child_borrow.dimensions.width;
                        line_height = line_height.max(child_borrow.dimensions.height);
                    }
                } else {
                    // Hijo bloque: finalizar la línea inline actual si la hubiera
                    if line_height > 0.0 {
                        max_line_width = max_line_width.max(current_x - self.dimensions.x);
                        current_y += line_height;
                        total_height += line_height;
                        line_height = 0.0;
                    }
                    current_x = self.dimensions.x;

                    child_borrow.dimensions.x = current_x;
                    child_borrow.dimensions.y = current_y;
                    child_borrow.layout(
                        current_x,
                        current_y,
                        self.dimensions.width,
                        parent_height,
                    );

                    let child_height = child_borrow.dimensions.height;
                    max_line_width = max_line_width.max(child_borrow.dimensions.width);
                    current_y += child_height;
                    total_height += child_height;
                }
            }

            // Cerrar la última línea si existía
            if line_height > 0.0 {
                max_line_width = max_line_width.max(current_x - self.dimensions.x);
                total_height += line_height;
            }

            // Si este elemento en sí mismo es inline (p. ej. un <span>),
            // su ancho y alto colapsan a su contenido
            if is_inline(&styled) {
                self.dimensions.width = max_line_width;
                self.dimensions.height = total_height;
            } else {
                // Elemento de bloque: usa el alto explícito de CSS o colapsa a la suma del alto de hijos
                self.dimensions.height = get_explicit_height(&styled, parent_height).unwrap_or(total_height);
            }
        }
    }
}

/// Divide una cadena de texto en líneas de forma segura (cortando por palabras/espacios)
/// basándose en los anchos devuedos por Fontdue.
fn wrap_text(
    text: &str,
    font: &fontdue::Font,
    font_size: f32,
    first_line_avail_width: f32,
    subsequent_lines_max_width: f32,
) -> Vec<(String, f32)> {
    let mut lines = Vec::new();
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return lines;
    }

    let space_width = font.metrics(' ', font_size).advance_width;
    let mut current_line = String::new();
    let mut current_line_width = 0.0f32;
    let mut is_first_line = true;

    for word in words {
        let mut word_width = 0.0f32;
        for c in word.chars() {
            word_width += font.metrics(c, font_size).advance_width;
        }

        let mut limit = if is_first_line {
            first_line_avail_width
        } else {
            subsequent_lines_max_width
        };

        // Si la línea actual ya tiene texto, necesitamos añadir un espacio antes de la palabra
        let space_needed = !current_line.is_empty();
        let added_width = if space_needed {
            space_width + word_width
        } else {
            word_width
        };

        if current_line_width + added_width <= limit {
            if space_needed {
                current_line.push(' ');
            }
            current_line.push_str(word);
            current_line_width += added_width;
        } else {
            // No cabe en la línea actual. Si no está vacía, la guardamos
            if !current_line.is_empty() {
                lines.push((current_line.clone(), current_line_width));
                current_line.clear();
                current_line_width = 0.0;
                is_first_line = false;
                limit = subsequent_lines_max_width;
            }

            // Intentamos meter la palabra en una nueva línea vacía
            if word_width <= limit {
                current_line.push_str(word);
                current_line_width = word_width;
            } else {
                // La palabra es demasiado larga incluso para una línea nueva vacía.
                // Se divide carácter por carácter.
                for c in word.chars() {
                    let char_width = font.metrics(c, font_size).advance_width;
                    if current_line_width + char_width <= limit {
                        current_line.push(c);
                        current_line_width += char_width;
                    } else {
                        // Guardar la línea actual y empezar una nueva
                        if !current_line.is_empty() {
                            lines.push((current_line.clone(), current_line_width));
                            current_line.clear();
                            is_first_line = false;
                            limit = subsequent_lines_max_width;
                        }
                        current_line.push(c);
                        current_line_width = char_width;
                    }
                }
            }
        }
    }

    if !current_line.is_empty() {
        lines.push((current_line, current_line_width));
    }

    lines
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

    #[test]
    fn test_inline_formatting_context_horizontal_stacking() {
        let html = "<html><body><div><span>Hello</span><span>World</span></div></body></html>";
        let dom = DOMTree::parse(html);
        let css = "
            body { width: 500px; }
            span { font-size: 10px; }
        ";
        let rules = parse_css(css);
        let style_tree = StyleTree::build(dom.root, &rules);
        let layout_tree = LayoutTree::build(style_tree.root, 800.0, 600.0);

        let html_layout = &layout_tree.root.borrow().children[0];
        let body_layout = &html_layout.borrow().children[0];
        let div_layout = &body_layout.borrow().children[0];
        
        let span1 = &div_layout.borrow().children[0];
        let span2 = &div_layout.borrow().children[1];

        // span1 y span2 deben estar alineados en el mismo Y y apilarse horizontalmente en X
        assert_eq!(span1.borrow().dimensions.y, span2.borrow().dimensions.y);
        assert_eq!(span1.borrow().dimensions.x, 0.0);
        
        let span1_width = span1.borrow().dimensions.width;
        let span2_width = span2.borrow().dimensions.width;
        
        // El span2 debe comenzar justo donde termina el span1 (apilamiento horizontal)
        assert_eq!(span2.borrow().dimensions.x, span1_width);
        assert_eq!(span2.borrow().dimensions.width, span2_width);

        // El div debe tener el ancho heredado de 500 y el alto colapsado de la línea (10 * 1.2 = 12.0)
        assert_eq!(div_layout.borrow().dimensions.width, 500.0);
        assert_eq!(div_layout.borrow().dimensions.height, 12.0);

        layout_tree.print();
    }

    #[test]
    fn test_inline_formatting_context_wrapping() {
        let html = "<html><body><div>Short text and then a verylongwordthatdoesnotfitatall inside the box</div></body></html>";
        let dom = DOMTree::parse(html);
        let css = "
            body { width: 100px; }
            div { font-size: 10px; }
        ";
        let rules = parse_css(css);
        let style_tree = StyleTree::build(dom.root, &rules);
        let layout_tree = LayoutTree::build(style_tree.root, 800.0, 600.0);

        let html_layout = &layout_tree.root.borrow().children[0];
        let body_layout = &html_layout.borrow().children[0];
        let div_layout = &body_layout.borrow().children[0];

        // El texto es el primer hijo del div en el layout
        let text_layout = &div_layout.borrow().children[0];

        // Debe haberse dividido en múltiples líneas (Line Boxes) debido a la restricción de ancho (100px)
        let children_count = text_layout.borrow().children.len();
        assert!(children_count > 1, "Debería haber múltiples líneas pero tiene {}", children_count);

        // El alto del div debe recalcularse como la suma de las alturas de los Line Boxes (n * (10 * 1.2) = n * 12.0)
        let expected_height = children_count as f32 * 12.0;
        assert_eq!(div_layout.borrow().dimensions.height, expected_height);

        // Ninguna de las líneas hijas debe superar el ancho disponible de 100px
        for child in &text_layout.borrow().children {
            let width = child.borrow().dimensions.width;
            assert!(width <= 100.0, "El ancho de línea {} supera el límite de 100", width);
        }

        layout_tree.print();
    }
}
