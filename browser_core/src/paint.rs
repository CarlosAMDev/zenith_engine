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

/// Lista plana secuencial de comandos de dibujo (DisplayList).
///
/// Desacopla la lógica geométrica del layout de la API gráfica o backend de renderizado.
#[derive(Debug, Clone)]
pub struct DisplayList {
    pub commands: Vec<DisplayCommand>,
}

impl DisplayList {
    /// Construye una lista de visualización a partir de la raíz del árbol de layout.
    pub fn build(layout_root: &Rc<RefCell<LayoutNode>>) -> Self {
        let mut commands = Vec::new();
        Self::build_node(layout_root, &mut commands);
        DisplayList { commands }
    }

    /// Método recursivo para aplanar el LayoutTree en comandos de dibujo secuenciales.
    fn build_node(node: &Rc<RefCell<LayoutNode>>, commands: &mut Vec<DisplayCommand>) {
        let node_borrow = node.borrow();
        let styled_borrow = node_borrow.styled_node.borrow();
        let dom_borrow = styled_borrow.node.borrow();

        // 1. Si es un Elemento HTML, se comprueba si tiene color de fondo especificado en CSS
        if let NodeData::Element { .. } = &dom_borrow.data {
            if let Some(bg_color) = styled_borrow.specified_values.get("background-color") {
                commands.push(DisplayCommand::DrawRect {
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
            if node_borrow.children.is_empty() {
                let display_text = node_borrow.text_override.as_ref().unwrap_or(text);
                let trimmed = display_text.trim();
                if !trimmed.is_empty() {
                    // Si no se especifica un color, se asume negro por defecto (#000000)
                    let text_color = styled_borrow.specified_values.get("color")
                        .cloned()
                        .unwrap_or_else(|| "#000000".to_string());

                    commands.push(DisplayCommand::DrawText {
                        x: node_borrow.dimensions.x,
                        y: node_borrow.dimensions.y,
                        text: trimmed.to_string(),
                        color: text_color,
                    });
                }
            }
        }

        // 3. Procesar recursivamente todos los hijos
        for child in &node_borrow.children {
            Self::build_node(child, commands);
        }
    }

    /// Método utilitario para imprimir la lista de comandos con fines de depuración.
    pub fn print(&self) {
        println!("--- DISPLAY LIST ({} commands) ---", self.commands.len());
        for (idx, cmd) in self.commands.iter().enumerate() {
            match cmd {
                DisplayCommand::DrawRect { x, y, width, height, color } => {
                    println!("  [{}] DrawRect(x={}, y={}, w={}, h={}, color=\"{}\")", idx, x, y, width, height, color);
                }
                DisplayCommand::DrawText { x, y, text, color } => {
                    println!("  [{}] DrawText(x={}, y={}, text=\"{}\", color=\"{}\")", idx, x, y, text, color);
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

        // Debería generar:
        // 1. DrawRect para el body (color = white)
        // 2. DrawRect para el header div (color = blue)
        // 3. DrawText para "Titulo" (color = red, desde el header)
        // 4. DrawText para "Parrafo" (color = black, heredado o asignado al div)
        assert_eq!(display_list.commands.len(), 4);

        // Comando 0: Body background rect
        if let DisplayCommand::DrawRect { color, .. } = &display_list.commands[0] {
            assert_eq!(color, "white");
        } else {
            panic!("Expected DrawRect for body");
        }

        // Comando 1: Header div background rect
        if let DisplayCommand::DrawRect { color, .. } = &display_list.commands[1] {
            assert_eq!(color, "blue");
        } else {
            panic!("Expected DrawRect for header div");
        }

        // Comando 2: Header text
        if let DisplayCommand::DrawText { text, color, .. } = &display_list.commands[2] {
            assert_eq!(text, "Titulo");
            assert_eq!(color, "red");
        } else {
            panic!("Expected DrawText for Header text");
        }

        // Comando 3: Paragraph text
        if let DisplayCommand::DrawText { text, color, .. } = &display_list.commands[3] {
            assert_eq!(text, "Parrafo");
            assert_eq!(color, "black");
        } else {
            panic!("Expected DrawText for Paragraph text");
        }

        display_list.print();
    }
}
