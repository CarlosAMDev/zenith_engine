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

/// Tipo de contexto de formato del Layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutContextType {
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

/// Calcula el ancho de texto utilizando Fontdue con advance width y kerning.
pub fn calculate_text_width(styled_node: &StyledNode, text: &str) -> f32 {
    let font = get_layout_font();
    let font_size_str = styled_node.specified_values.get("font-size");
    let font_size = font_size_str
        .and_then(|s| parse_pixel_value(s))
        .unwrap_or(16.0); // 16px por defecto
    let mut width = 0.0f32;
    let mut prev_char: Option<char> = None;
    for c in text.chars() {
        let adv = font.metrics(c, font_size).advance_width;
        let kern = if let Some(prev) = prev_char {
            font.horizontal_kern(prev, c, font_size).unwrap_or(0.0)
        } else {
            0.0
        };
        width += adv + kern;
        prev_char = Some(c);
    }
    width
}

/// Estructura que representa una línea física de texto.
#[derive(Debug, Clone)]
pub struct LineBox {
    pub dimensions: Rect,
    pub text: String,
    pub styled_node: Rc<RefCell<StyledNode>>,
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
    /// El tipo de contexto de formato de layout (Block o Inline).
    pub context_type: LayoutContextType,
    /// Texto asignado a esta sub-caja (Line Box) si se ha dividido.
    pub text_override: Option<String>,
    /// Líneas físicas de texto calculadas.
    pub line_boxes: Vec<LineBox>,
}

impl LayoutNode {
    /// Crea un nuevo nodo de layout a partir de un nodo de estilo.
    pub fn new(styled_node: Rc<RefCell<StyledNode>>) -> Self {
        let is_node_inline = is_inline(&styled_node.borrow());
        let mut fc = if is_node_inline {
            FormattingContext::Inline
        } else {
            FormattingContext::Block
        };

        let mut context_type = if is_node_inline {
            LayoutContextType::Inline
        } else {
            LayoutContextType::Block
        };

        if context_type == LayoutContextType::Block {
            let has_inline_or_text_child = styled_node.borrow().children.iter().any(|child_styled| {
                is_inline(&child_styled.borrow())
            });
            if has_inline_or_text_child {
                context_type = LayoutContextType::Inline;
                fc = FormattingContext::Inline;
            }
        }

        LayoutNode {
            styled_node,
            dimensions: Rect::default(),
            children: Vec::new(),
            formatting_context: fc,
            context_type,
            text_override: None,
            line_boxes: Vec::new(),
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
                let treat_as_inline = self.context_type == LayoutContextType::Inline || child_is_inline;
                let is_child_text = {
                    let child_styled = child_borrow.styled_node.borrow();
                    matches!(child_styled.node.borrow().data, NodeData::Text { .. })
                };

                if treat_as_inline {
                    if is_child_text {
                        let text = {
                            let child_styled = child_borrow.styled_node.borrow();
                            match &child_styled.node.borrow().data {
                                NodeData::Text { text } => text.clone(),
                                _ => String::new(),
                            }
                        };
                        let font_size = {
                            let child_styled = child_borrow.styled_node.borrow();
                            let font_size_str = child_styled.specified_values.get("font-size");
                            font_size_str
                                .and_then(|s| parse_pixel_value(s))
                                .unwrap_or(16.0)
                        };

                        let avail_width = self.dimensions.width - (current_x - self.dimensions.x);
                        let wrapped = wrap_text(&child_borrow.styled_node, &text, avail_width, self.dimensions.width);

                        child_borrow.children.clear();
                        child_borrow.line_boxes.clear();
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
                            child_borrow.children.push(Rc::clone(&line_node));
                            let styled_node_clone = Rc::clone(&child_borrow.styled_node);
                            child_borrow.line_boxes.push(LineBox {
                                dimensions: line_node.borrow().dimensions,
                                text: String::new(),
                                styled_node: styled_node_clone,
                            });
                        } else {
                            for (line_text, line_width) in wrapped {
                                let line_node = Rc::new(RefCell::new(LayoutNode::new_with_text(Rc::clone(&child_borrow.styled_node), line_text.clone())));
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
                                child_borrow.children.push(Rc::clone(&line_node));
                                let styled_node_clone = Rc::clone(&child_borrow.styled_node);
                                child_borrow.line_boxes.push(LineBox {
                                    dimensions: line_node.borrow().dimensions,
                                    text: line_text,
                                    styled_node: styled_node_clone,
                                });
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

/// Tipo de elemento inline (fragmento de texto, espacio en blanco, o cambio de estilo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineItemType {
    Text(String),
    Whitespace,
    StyleChange,
}

/// Estructura temporal que almacena las dimensiones calculadas para elementos inline.
#[derive(Debug, Clone)]
pub struct InlineItem {
    pub item_type: InlineItemType,
    pub width: f32,
    pub height: f32,
    pub advance_widths: Vec<f32>,
    pub kernings: Vec<f32>,
    pub styled_node: Rc<RefCell<StyledNode>>,
}

/// Construye una lista de InlineItems para un nodo de estilo y texto.
pub fn build_inline_items(styled_node: &Rc<RefCell<StyledNode>>, text: &str) -> Vec<InlineItem> {
    let font = get_layout_font();
    let font_size = {
        let styled = styled_node.borrow();
        styled.specified_values.get("font-size")
            .and_then(|s| parse_pixel_value(s))
            .unwrap_or(16.0)
    };
    let height = font_size * 1.2;

    let mut items = Vec::new();

    // Preservar inicio de estilo tipográfico
    items.push(InlineItem {
        item_type: InlineItemType::StyleChange,
        width: 0.0,
        height: 0.0,
        advance_widths: Vec::new(),
        kernings: Vec::new(),
        styled_node: Rc::clone(styled_node),
    });

    let mut current_word = String::new();
    let push_word = |word: &str, items: &mut Vec<InlineItem>| {
        if word.is_empty() { return; }
        let mut advance_widths = Vec::new();
        let mut kernings = Vec::new();
        let mut total_width = 0.0;
        let mut prev_char: Option<char> = None;
        for c in word.chars() {
            let adv = font.metrics(c, font_size).advance_width;
            let kern = if let Some(prev) = prev_char {
                font.horizontal_kern(prev, c, font_size).unwrap_or(0.0)
            } else {
                0.0
            };
            advance_widths.push(adv);
            kernings.push(kern);
            total_width += adv + kern;
            prev_char = Some(c);
        }
        items.push(InlineItem {
            item_type: InlineItemType::Text(word.to_string()),
            width: total_width,
            height,
            advance_widths,
            kernings,
            styled_node: Rc::clone(styled_node),
        });
    };

    for c in text.chars() {
        if c.is_whitespace() {
            if !current_word.is_empty() {
                push_word(&current_word, &mut items);
                current_word.clear();
            }
            let adv = font.metrics(' ', font_size).advance_width;
            items.push(InlineItem {
                item_type: InlineItemType::Whitespace,
                width: adv,
                height,
                advance_widths: vec![adv],
                kernings: vec![0.0],
                styled_node: Rc::clone(styled_node),
            });
        } else {
            current_word.push(c);
        }
    }
    if !current_word.is_empty() {
        push_word(&current_word, &mut items);
    }

    // Preservar fin de estilo tipográfico
    items.push(InlineItem {
        item_type: InlineItemType::StyleChange,
        width: 0.0,
        height: 0.0,
        advance_widths: Vec::new(),
        kernings: Vec::new(),
        styled_node: Rc::clone(styled_node),
    });

    items
}

/// Divide una cadena de texto en líneas basándose en la lista de InlineItems y métricas de Fontdue con kerning.
fn wrap_text(
    styled_node: &Rc<RefCell<StyledNode>>,
    text: &str,
    first_line_avail_width: f32,
    subsequent_lines_max_width: f32,
) -> Vec<(String, f32)> {
    let items = build_inline_items(styled_node, text);
    let mut lines = Vec::new();
    if items.is_empty() {
        return lines;
    }

    let mut current_line_items: Vec<InlineItem> = Vec::new();
    let mut current_width = 0.0f32;
    let mut is_first_line = true;
    
    let mut i = 0;
    while i < items.len() {
        let limit = if is_first_line {
            first_line_avail_width
        } else {
            subsequent_lines_max_width
        };

        let item = &items[i];
        
        match &item.item_type {
            InlineItemType::Text(word) => {
                let item_width = item.width;
                if current_width + item_width <= limit {
                    current_line_items.push(item.clone());
                    current_width += item_width;
                    i += 1;
                } else {
                    // Si supera el límite y tenemos algún espacio en blanco en la línea actual, 
                    // rompemos en el último espacio en blanco disponible.
                    let last_space_idx = current_line_items.iter().rposition(|x| x.item_type == InlineItemType::Whitespace);
                    if let Some(space_idx) = last_space_idx {
                        // Encontrado un espacio en blanco para romper la línea
                        // Extraemos los elementos que se quedan en esta línea
                        let remaining_items: Vec<InlineItem> = current_line_items.drain((space_idx + 1)..).collect();
                        // Eliminamos el espacio en blanco al final de la línea actual
                        current_line_items.pop(); 
                        
                        // Guardar la línea actual
                        let (line_str, line_w) = rebuild_line_string(&current_line_items);
                        lines.push((line_str, line_w));
                        
                        // Empezar una nueva línea con los elementos sobrantes
                        current_line_items = remaining_items;
                        current_width = current_line_items.iter().map(|item| item.width).sum();
                        is_first_line = false;
                        
                        // No incrementamos `i` porque aún debemos procesar el item actual en la nueva línea
                    } else {
                        // Si no hay ningún espacio en blanco en la línea actual para romper,
                        // y la línea no está vacía, forzamos el salto a una nueva línea vacía.
                        if !current_line_items.is_empty() {
                            let (line_str, line_w) = rebuild_line_string(&current_line_items);
                            lines.push((line_str, line_w));
                            current_line_items.clear();
                            current_width = 0.0;
                            is_first_line = false;
                        } else {
                            if is_first_line && first_line_avail_width < subsequent_lines_max_width {
                                lines.push((String::new(), 0.0));
                                is_first_line = false;
                                // No incrementamos `i` para que reintente en la siguiente línea
                            } else {
                                // Si la palabra en sí misma supera el límite en una línea vacía,
                                // la forzamos a caber dividiéndola por caracteres.
                                let font = get_layout_font();
                                let font_size = {
                                    let styled = item.styled_node.borrow();
                                    styled.specified_values.get("font-size")
                                        .and_then(|s| parse_pixel_value(s))
                                        .unwrap_or(16.0)
                                };
                                let mut prev_char: Option<char> = None;
                                let mut char_accum = String::new();
                                let mut char_width_accum = 0.0;
                                
                                for c in word.chars() {
                                    let adv = font.metrics(c, font_size).advance_width;
                                    let kern = if let Some(prev) = prev_char {
                                        font.horizontal_kern(prev, c, font_size).unwrap_or(0.0)
                                    } else {
                                        0.0
                                    };
                                    let char_width = adv + kern;
                                    if char_width_accum + char_width <= limit {
                                        char_accum.push(c);
                                        char_width_accum += char_width;
                                    } else {
                                        if !char_accum.is_empty() {
                                            lines.push((char_accum.clone(), char_width_accum));
                                            char_accum.clear();
                                            is_first_line = false;
                                        }
                                        char_accum.push(c);
                                        char_width_accum = char_width;
                                    }
                                    prev_char = Some(c);
                                }
                                if !char_accum.is_empty() {
                                    lines.push((char_accum, char_width_accum));
                                    is_first_line = false;
                                }
                                i += 1;
                            }
                        }
                    }
                }
            }
            InlineItemType::Whitespace => {
                let item_width = item.width;
                if current_width + item_width <= limit {
                    current_line_items.push(item.clone());
                    current_width += item_width;
                } else {
                    // Espacio que supera el límite al final de la línea: simplemente rompemos la línea actual
                    let (line_str, line_w) = rebuild_line_string(&current_line_items);
                    lines.push((line_str, line_w));
                    current_line_items.clear();
                    current_width = 0.0;
                    is_first_line = false;
                }
                i += 1;
            }
            InlineItemType::StyleChange => {
                current_line_items.push(item.clone());
                i += 1;
            }
        }
    }

    if !current_line_items.is_empty() {
        let (line_str, line_w) = rebuild_line_string(&current_line_items);
        lines.push((line_str, line_w));
    }

    lines
}

fn rebuild_line_string(items: &[InlineItem]) -> (String, f32) {
    let mut line_str = String::new();
    let mut line_w = 0.0;
    for item in items {
        match &item.item_type {
            InlineItemType::Text(word) => {
                line_str.push_str(word);
                line_w += item.width;
            }
            InlineItemType::Whitespace => {
                line_str.push(' ');
                line_w += item.width;
            }
            InlineItemType::StyleChange => {}
        }
    }
    (line_str, line_w)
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
        assert_eq!(div_layout.borrow().context_type, LayoutContextType::Inline);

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
        assert_eq!(div_layout.borrow().context_type, LayoutContextType::Inline);

        // Ninguna de las líneas hijas debe superar el ancho disponible de 100px
        for child in &text_layout.borrow().children {
            let width = child.borrow().dimensions.width;
            assert!(width <= 100.0, "El ancho de línea {} supera el límite de 100", width);
        }

        layout_tree.print();
    }

    #[test]
    fn test_inline_items_generation_and_kerning() {
        let html = "<html><body><div>Test AV</div></body></html>";
        let dom = DOMTree::parse(html);
        let rules = parse_css("div { font-size: 16px; }");
        let style_tree = StyleTree::build(dom.root, &rules);
        
        let html_styled = &style_tree.root.borrow().children[0];
        let body_styled = &html_styled.borrow().children[0];
        let div_styled = &body_styled.borrow().children[0];
        let text_styled = &div_styled.borrow().children[0];

        let items = build_inline_items(text_styled, "Test AV");
        
        // Debe contener StyleChange al inicio y al final, y Text/Whitespace en el medio
        assert!(items.len() >= 4);
        assert_eq!(items[0].item_type, InlineItemType::StyleChange);
        assert_eq!(items[items.len() - 1].item_type, InlineItemType::StyleChange);

        // Debería tener dos elementos de texto ("Test" y "AV") y un espacio en blanco
        let mut text_items = Vec::new();
        let mut whitespace_count = 0;
        for item in &items {
            match &item.item_type {
                InlineItemType::Text(w) => text_items.push(w.clone()),
                InlineItemType::Whitespace => whitespace_count += 1,
                _ => {}
            }
        }

        assert_eq!(text_items, vec!["Test".to_string(), "AV".to_string()]);
        assert_eq!(whitespace_count, 1);

        // Verificar que las dimensiones de los caracteres individuales tienen avance y kerning
        for item in &items {
            if let InlineItemType::Text(ref w) = item.item_type {
                assert_eq!(item.advance_widths.len(), w.len());
                assert_eq!(item.kernings.len(), w.len());
            }
        }
    }

    #[test]
    fn test_inline_formatting_context_wrapping_middle_of_line() {
        // Calcular dinámicamente las dimensiones con la fuente real del sistema
        let font_size = 10.0;
        let font = get_layout_font();
        
        let mut width_hello = 0.0;
        let mut prev_char: Option<char> = None;
        for c in "HelloLarge".chars() {
            let adv = font.metrics(c, font_size).advance_width;
            let kern = prev_char.map(|p| font.horizontal_kern(p, c, font_size).unwrap_or(0.0)).unwrap_or(0.0);
            width_hello += adv + kern;
            prev_char = Some(c);
        }
        
        let mut width_world = 0.0;
        prev_char = None;
        for c in "WorldLarge".chars() {
            let adv = font.metrics(c, font_size).advance_width;
            let kern = prev_char.map(|p| font.horizontal_kern(p, c, font_size).unwrap_or(0.0)).unwrap_or(0.0);
            width_world += adv + kern;
            prev_char = Some(c);
        }

        // El viewport debe ser menor que HelloLarge + WorldLarge, pero mayor que HelloLarge y mayor que WorldLarge
        let viewport_width = width_hello + width_world - 5.0;

        let html = "<html><body><div id=\"container\"><span>HelloLarge</span>WorldLarge</div></body></html>";
        let dom = DOMTree::parse(html);
        
        // Generamos la regla CSS con el ancho calculado dinámicamente
        let css = format!("
            body {{ width: {}px; }}
            span {{ font-size: 10px; }}
            div {{ font-size: 10px; }}
        ", viewport_width);
        
        let rules = parse_css(&css);
        let style_tree = StyleTree::build(dom.root, &rules);
        let layout_tree = LayoutTree::build(style_tree.root, viewport_width, 600.0);

        let html_layout = &layout_tree.root.borrow().children[0];
        let body_layout = &html_layout.borrow().children[0];
        let div_layout = &body_layout.borrow().children[0];

        let span_layout = &div_layout.borrow().children[0];
        let text_layout = &div_layout.borrow().children[1];

        // El span debe empezar en x = 0
        assert_eq!(span_layout.borrow().dimensions.x, 0.0);

        // El nodo de texto "WorldLarge" debe haberse envuelto a la siguiente línea
        let children_count = text_layout.borrow().children.len();
        assert_eq!(children_count, 2);

        // La segunda línea física del texto debe contener "WorldLarge" completa
        let line2 = &text_layout.borrow().children[1];
        assert_eq!(line2.borrow().text_override.as_ref().unwrap(), "WorldLarge");
        assert_eq!(line2.borrow().dimensions.x, 0.0);
        assert_eq!(line2.borrow().dimensions.y, span_layout.borrow().dimensions.y + 12.0);

        layout_tree.print();
    }
}
