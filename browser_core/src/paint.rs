use std::rc::Rc;
use std::cell::RefCell;
use html_parser::NodeData;
use crate::layout::LayoutNode;

/// Comandos de dibujo geométricos abstractos y puros.
#[derive(Debug, PartialEq, Clone)]
pub enum DisplayCommand {
    /// Comando para dibujar un rectángulo relleno.
    DrawRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: String,
    },
    /// Comando para dibujar un bloque de texto.
    DrawText {
        x: f32,
        y: f32,
        text: String,
        color: String,
    },
}

/// Representa una capa de composición (Compositor Layer) independiente.
///
/// Permite agrupar comandos de dibujo por su origen lógico o por la frecuencia
/// con la que cambian sus propiedades.
#[derive(Debug, Clone, PartialEq)]
pub struct CompositorLayer {
    pub name: String,
    pub commands: Vec<DisplayCommand>,
}

/// Lista de visualización estructurada por capas de composición (DisplayList).
///
/// Desacopla la lógica geométrica del layout de la API gráfica o backend de renderizado.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayList {
    pub layers: Vec<CompositorLayer>,
}

impl DisplayList {
    /// Construye una lista de visualización a partir de la raíz del árbol de layout,
    /// clasificando los elementos en capas independientes de composición.
    pub fn build(layout_root: &Rc<RefCell<LayoutNode>>) -> Self {
        let mut layers = Vec::new();
        // Capa por defecto inicial
        layers.push(CompositorLayer {
            name: "Default Layer".to_string(),
            commands: Vec::new(),
        });

        Self::build_node(layout_root, &mut layers, 0);

        // Eliminar las capas que hayan quedado vacías
        layers.retain(|l| !l.commands.is_empty());

        DisplayList { layers }
    }

    /// Método recursivo para procesar el LayoutTree, generando y heredando capas de composición.
    fn build_node(
        node: &Rc<RefCell<LayoutNode>>,
        layers: &mut Vec<CompositorLayer>,
        mut active_layer_idx: usize,
    ) {
        let node_borrow = node.borrow();
        let styled_borrow = node_borrow.styled_node.borrow();
        let dom_borrow = styled_borrow.node.borrow();

        // Determinar si este nodo crea su propia capa de composición
        let mut should_create_layer = false;
        let mut layer_name = String::new();

        match &dom_borrow.data {
            NodeData::Document => {
                should_create_layer = true;
                layer_name = "Root Layer".to_string();
            }
            NodeData::Element { name, attributes } => {
                if name == "html" {
                    should_create_layer = true;
                    layer_name = "Root Layer".to_string();
                } else if name == "body" {
                    should_create_layer = true;
                    layer_name = "Background Layer".to_string();
                } else if let Some(id) = attributes.get("id") {
                    if id == "header" {
                        should_create_layer = true;
                        layer_name = "Header Layer".to_string();
                    } else if id == "footer" {
                        should_create_layer = true;
                        layer_name = "Footer Layer".to_string();
                    }
                }
            }
            _ => {}
        }

        if should_create_layer {
            layers.push(CompositorLayer {
                name: layer_name,
                commands: Vec::new(),
            });
            active_layer_idx = layers.len() - 1;
        }

        let layer = &mut layers[active_layer_idx];

        // 1. Si es un Elemento HTML, se comprueba si tiene color de fondo especificado en CSS
        if let NodeData::Element { .. } = &dom_borrow.data {
            if let Some(bg_color) = styled_borrow.specified_values.get("background-color") {
                layer.commands.push(DisplayCommand::DrawRect {
                    x: node_borrow.dimensions.x,
                    y: node_borrow.dimensions.y,
                    width: node_borrow.dimensions.width,
                    height: node_borrow.dimensions.height,
                    color: bg_color.clone(),
                });
            }
        }

        // 2. Si es un Nodo de Texto, se crea el comando para dibujar el texto con el color calculado
        if let NodeData::Text { text } = &dom_borrow.data {
            if node_borrow.line_boxes.is_empty() {
                if node_borrow.children.is_empty() {
                    let display_text = node_borrow.text_override.as_ref().unwrap_or(text);
                    let trimmed = display_text.trim();
                    if !trimmed.is_empty() {
                        let text_color = styled_borrow.specified_values.get("color")
                            .cloned()
                            .unwrap_or_else(|| "#000000".to_string());

                        layer.commands.push(DisplayCommand::DrawText {
                            x: node_borrow.dimensions.x,
                            y: node_borrow.dimensions.y,
                            text: trimmed.to_string(),
                            color: text_color,
                        });
                    }
                }
            } else {
                for line in &node_borrow.line_boxes {
                    let trimmed = line.text.trim();
                    if !trimmed.is_empty() {
                        let line_styled = line.styled_node.borrow();
                        let text_color = line_styled.specified_values.get("color")
                            .cloned()
                            .unwrap_or_else(|| "#000000".to_string());

                        layer.commands.push(DisplayCommand::DrawText {
                            x: line.dimensions.x,
                            y: line.dimensions.y,
                            text: trimmed.to_string(),
                            color: text_color,
                        });
                    }
                }
            }
        }

        // 3. Procesar recursivamente todos los hijos
        let is_text_node = matches!(dom_borrow.data, NodeData::Text { .. });
        if !(is_text_node && !node_borrow.line_boxes.is_empty()) {
            for child in &node_borrow.children {
                Self::build_node(child, layers, active_layer_idx);
            }
        }
    }

    /// Método utilitario para imprimir la lista de capas y sus comandos con fines de depuración.
    pub fn print(&self) {
        println!("--- DISPLAY LIST ({} layers) ---", self.layers.len());
        for (l_idx, layer) in self.layers.iter().enumerate() {
            println!("  Layer #{} \"{}\" ({} commands):", l_idx, layer.name, layer.commands.len());
            for (c_idx, cmd) in layer.commands.iter().enumerate() {
                match cmd {
                    DisplayCommand::DrawRect { x, y, width, height, color } => {
                        println!("    [{}] DrawRect(x={}, y={}, w={}, h={}, color=\"{}\")", c_idx, x, y, width, height, color);
                    }
                    DisplayCommand::DrawText { x, y, text, color } => {
                        println!("    [{}] DrawText(x={}, y={}, text=\"{}\", color=\"{}\")", c_idx, x, y, text, color);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use html_parser::DOMTree;
    use crate::css_parser::parse_css;
    use crate::style::StyleTree;
    use crate::layout::LayoutTree;

    #[test]
    fn test_display_list_generation() {
        let html = "<html><body><div id=\"header\">Titulo</div><div>Parrafo</div></body></html>";
        let dom = DOMTree::parse(html);

        let css = "
            body {
                background-color: white;
            }
            div {
                color: black;
            }
            #header {
                background-color: blue;
                color: red;
            }
        ";
        let rules = parse_css(css);
        let style_tree = StyleTree::build(dom.root, &rules);
        let layout_tree = LayoutTree::build(style_tree.root, 800.0, 600.0);

        let display_list = DisplayList::build(&layout_tree.root);
        assert_eq!(display_list.layers.len(), 2);

        // Capa 0: Background Layer
        let bg_layer = &display_list.layers[0];
        assert_eq!(bg_layer.name, "Background Layer");
        assert_eq!(bg_layer.commands.len(), 2);
        if let DisplayCommand::DrawRect { color, .. } = &bg_layer.commands[0] {
            assert_eq!(color, "white");
        } else {
            panic!("Expected DrawRect for body in Background Layer");
        }
        if let DisplayCommand::DrawText { text, color, .. } = &bg_layer.commands[1] {
            assert_eq!(text, "Parrafo");
            assert_eq!(color, "black");
        } else {
            panic!("Expected DrawText for Paragraph in Background Layer");
        }

        // Capa 1: Header Layer
        let header_layer = &display_list.layers[1];
        assert_eq!(header_layer.name, "Header Layer");
        assert_eq!(header_layer.commands.len(), 2);
        if let DisplayCommand::DrawRect { color, .. } = &header_layer.commands[0] {
            assert_eq!(color, "blue");
        } else {
            panic!("Expected DrawRect for header in Header Layer");
        }
        if let DisplayCommand::DrawText { text, color, .. } = &header_layer.commands[1] {
            assert_eq!(text, "Titulo");
            assert_eq!(color, "red");
        } else {
            panic!("Expected DrawText for Title in Header Layer");
        }

        display_list.print();
    }
}
