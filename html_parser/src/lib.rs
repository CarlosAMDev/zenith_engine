use std::rc::{Rc, Weak};
use std::cell::RefCell;
use std::collections::HashMap;

/// Representación de un token de HTML.
///
/// Todas las cadenas de texto (`&'a str`) son referencias prestadas directamente
/// de la cadena HTML de entrada original, lo que permite un análisis "zero-copy"
/// de alto rendimiento y libre de asignaciones de memoria adicionales en el heap.
#[derive(Debug, PartialEq, Eq)]
pub enum Token<'a> {
    /// Etiqueta de apertura, ej: `<div class="container" disabled>` o `<img src="a.jpg"/>`.
    StartTag {
        /// Nombre de la etiqueta (ej: "div", "img").
        name: &'a str,
        /// Indica si la etiqueta es auto-cerrada (ej: `<img />`).
        self_closing: bool,
        /// Atributos como pares llave-valor (ej: `[("class", "container"), ("disabled", "")]`).
        attributes: Vec<(&'a str, &'a str)>,
    },
    /// Etiqueta de cierre, ej: `</div>`.
    EndTag {
        /// Nombre de la etiqueta (ej: "div").
        name: &'a str,
    },
    /// Contenido de texto (Character Data).
    Character(&'a str),
    /// Comentario, ej: `<!-- comentario -->`.
    Comment(&'a str),
}

/// Tokenizador HTML que procesa una cadena de entrada y emite tokens.
pub struct Tokenizer<'a> {
    input: &'a str,
    cursor: usize,
}

impl<'a> Tokenizer<'a> {
    /// Crea una nueva instancia de `Tokenizer` para la cadena HTML provista.
    pub fn new(input: &'a str) -> Self {
        Self { input, cursor: 0 }
    }

    /// Retorna la porción de texto restante que falta por procesar.
    #[inline]
    fn remaining(&self) -> &'a str {
        &self.input[self.cursor..]
    }

    /// Avanza el cursor de lectura en `n` bytes de forma segura.
    #[inline]
    fn advance(&mut self, n: usize) {
        self.cursor = std::cmp::min(self.cursor + n, self.input.len());
    }
}

/// Escanea la cadena buscando el fin de una etiqueta (`>`),
/// ignorando los caracteres `>` que se encuentren dentro de comillas simples o dobles.
fn find_tag_end(input: &str) -> Option<usize> {
    let mut in_double_quote = false;
    let mut in_single_quote = false;
    let mut chars = input.char_indices();
    
    while let Some((idx, c)) = chars.next() {
        match c {
            '"' if !in_single_quote => {
                in_double_quote = !in_double_quote;
            }
            '\'' if !in_double_quote => {
                in_single_quote = !in_single_quote;
            }
            '>' if !in_double_quote && !in_single_quote => {
                return Some(idx);
            }
            _ => {}
        }
    }
    None
}

/// Parsea los atributos de una etiqueta HTML de forma "zero-copy".
fn parse_attributes(mut input: &str) -> Vec<(&str, &str)> {
    let mut attrs = Vec::new();
    while !input.is_empty() {
        input = input.trim_start();
        if input.is_empty() {
            break;
        }

        // Buscar el fin de la llave (key) hasta '=', espacio, '/' o '>'
        let key_end = input.find(|c: char| c == '=' || c.is_whitespace() || c == '/' || c == '>');
        let key = match key_end {
            Some(idx) => &input[..idx],
            None => {
                attrs.push((input, ""));
                break;
            }
        };

        if key.is_empty() {
            // Avanzar 1 carácter UTF-8 para evitar bucles infinitos en caso de caracteres inválidos
            let next_char_len = input.chars().next().map_or(1, |c| c.len_utf8());
            input = &input[next_char_len..];
            continue;
        }

        input = &input[key.len()..];
        input = input.trim_start();

        if input.starts_with('=') {
            input = &input[1..]; // Saltar el '='
            input = input.trim_start();

            if input.is_empty() {
                attrs.push((key, ""));
                break;
            }

            // El valor puede estar entre comillas dobles, simples o sin comillas
            if input.starts_with('"') {
                input = &input[1..];
                if let Some(end_quote) = input.find('"') {
                    let val = &input[..end_quote];
                    attrs.push((key, val));
                    input = &input[end_quote + 1..];
                } else {
                    attrs.push((key, input));
                    break;
                }
            } else if input.starts_with('\'') {
                input = &input[1..];
                if let Some(end_quote) = input.find('\'') {
                    let val = &input[..end_quote];
                    attrs.push((key, val));
                    input = &input[end_quote + 1..];
                } else {
                    attrs.push((key, input));
                    break;
                }
            } else {
                // Sin comillas: hasta el próximo espacio, '/' o '>'
                let val_end = input.find(|c: char| c.is_whitespace() || c == '/' || c == '>');
                match val_end {
                    Some(idx) => {
                        let val = &input[..idx];
                        attrs.push((key, val));
                        input = &input[idx..];
                    }
                    None => {
                        attrs.push((key, input));
                        break;
                    }
                }
            }
        } else {
            // Atributo booleano o sin valor implícito, ej: "disabled"
            attrs.push((key, ""));
        }
    }
    attrs
}

impl<'a> Iterator for Tokenizer<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.cursor >= self.input.len() {
            return None;
        }

        let rem = self.remaining();

        if rem.starts_with('<') {
            // Caso 1: Comentarios <!-- ... -->
            if rem.starts_with("<!--") {
                if let Some(end_idx) = rem.find("-->") {
                    let comment_content = &rem[4..end_idx];
                    self.advance(end_idx + 3);
                    return Some(Token::Comment(comment_content));
                } else {
                    // Si el comentario no tiene cierre, se toma todo lo restante
                    let comment_content = &rem[4..];
                    self.advance(rem.len());
                    return Some(Token::Comment(comment_content));
                }
            }
            
            // Caso 2: Etiqueta de cierre </... >
            if rem.starts_with("</") {
                if let Some(end_idx) = rem.find('>') {
                    let tag_name = rem[2..end_idx].trim();
                    self.advance(end_idx + 1);
                    return Some(Token::EndTag { name: tag_name });
                }
            }
            
            // Caso 3: Etiqueta de apertura <... >
            if rem.len() > 1 {
                let first_char = rem.chars().nth(1);
                if let Some(c) = first_char {
                    if c.is_ascii_alphabetic() {
                        if let Some(end_idx) = find_tag_end(rem) {
                            let tag_content = &rem[1..end_idx];
                            self.advance(end_idx + 1);

                            let mut self_closing = false;
                            let mut content = tag_content.trim();
                            if content.ends_with('/') {
                                self_closing = true;
                                content = content[..content.len() - 1].trim_end();
                            }

                            // Separar el nombre de la etiqueta de sus atributos
                            let (tag_name, attrs_part) = match content.find(char::is_whitespace) {
                                Some(idx) => (&content[..idx], &content[idx..]),
                                None => (content, ""),
                            };

                            let attributes = parse_attributes(attrs_part);

                            return Some(Token::StartTag {
                                name: tag_name,
                                self_closing,
                                attributes,
                            });
                        }
                    }
                }
            }
        }

        // Caso 4: Datos de caracteres (Character / Texto)
        // Buscamos el siguiente '<' que realmente inicie una etiqueta o comentario válido.
        let mut search_start = if rem.starts_with('<') { 1 } else { 0 };
        let mut next_tag_start = None;

        while let Some(relative_idx) = rem[search_start..].find('<') {
            let idx = search_start + relative_idx;
            if is_tag_start(rem, idx) {
                next_tag_start = Some(idx);
                break;
            }
            search_start = idx + 1;
        }

        match next_tag_start {
            Some(idx) => {
                let text = &rem[..idx];
                self.advance(idx);
                Some(Token::Character(text))
            }
            None => {
                let text = rem;
                self.advance(rem.len());
                Some(Token::Character(text))
            }
        }
    }
}

/// Determina si un carácter '<' en la posición `idx` inicia una etiqueta o comentario HTML válido.
fn is_tag_start(s: &str, idx: usize) -> bool {
    if s.len() <= idx + 1 {
        return false;
    }
    let after_lt = &s[idx + 1..];
    if after_lt.starts_with('!') || after_lt.starts_with('/') {
        return true;
    }
    if let Some(c) = after_lt.chars().next() {
        return c.is_ascii_alphabetic();
    }
    false
}

/// Datos contenidos dentro de un Nodo del DOM.
#[derive(Debug, Clone)]
pub enum NodeData {
    /// Nodo documento principal.
    Document,
    /// Elemento HTML (etiqueta) con su respectivo nombre y mapa de atributos.
    Element {
        name: String,
        attributes: HashMap<String, String>,
    },
    /// Nodo de texto (Character Data).
    Text {
        text: String,
    },
    /// Nodo de comentario.
    Comment {
        text: String,
    },
}

pub struct EventListeners(pub std::collections::HashMap<String, Vec<Box<dyn std::any::Any>>>);

impl std::fmt::Debug for EventListeners {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventListeners")
            .field("count", &self.0.len())
            .finish()
    }
}

/// Nodo jerárquico del DOMTree.
///
/// Implementa referencias seguras usando Rc/RefCell para los hijos y Weak/RefCell
/// para los padres para evitar ciclos de referencia en memoria (memory leaks).
#[derive(Debug)]
pub struct Node {
    pub data: NodeData,
    pub parent: Option<Weak<RefCell<Node>>>,
    pub children: Vec<Rc<RefCell<Node>>>,
    pub event_listeners: EventListeners,
}

impl Node {
    /// Crea una nueva instancia de nodo dentro de un Rc/RefCell.
    pub fn new(data: NodeData) -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(Node {
            data,
            parent: None,
            children: Vec::new(),
            event_listeners: EventListeners(std::collections::HashMap::new()),
        }))
    }
}

/// Representa el árbol completo del DOM generado tras el Tree Construction.
#[derive(Debug, Clone)]
pub struct DOMTree {
    pub root: Rc<RefCell<Node>>,
    pub dirty: Rc<RefCell<bool>>,
}

impl DOMTree {
    /// Parsea una cadena de HTML, ejecuta la tokenización y construye la estructura DOMTree.
    pub fn parse(input: &str) -> Self {
        let tokenizer = Tokenizer::new(input);
        let root = Node::new(NodeData::Document);
        let mut stack = vec![Rc::clone(&root)];

        for token in tokenizer {
            match token {
                Token::StartTag { name, self_closing, attributes } => {
                    let mut attr_map = HashMap::new();
                    for (k, v) in attributes {
                        attr_map.insert(k.to_string(), v.to_string());
                    }

                    let new_node = Node::new(NodeData::Element {
                        name: name.to_string(),
                        attributes: attr_map,
                    });

                    // Vincular el padre al nodo superior actual del stack
                    let parent = stack.last().unwrap();
                    new_node.borrow_mut().parent = Some(Rc::downgrade(parent));
                    
                    // Añadir el nuevo nodo a la lista de hijos del padre
                    parent.borrow_mut().children.push(Rc::clone(&new_node));

                    if !self_closing {
                        stack.push(new_node);
                    }
                }
                Token::EndTag { name } => {
                    // Cerrar elementos buscando el correspondiente start tag de forma segura
                    if let Some(pos) = stack[1..].iter().rposition(|node| {
                        if let NodeData::Element { name: ref n, .. } = node.borrow().data {
                            n == name
                        } else {
                            false
                        }
                    }) {
                        // El índice real es pos + 1 ya que excluimos el root (Document)
                        stack.truncate(pos + 1);
                    }
                }
                Token::Character(text) => {
                    if text.is_empty() {
                        continue;
                    }

                    let parent = stack.last().unwrap();
                    let mut parent_borrow = parent.borrow_mut();

                    // Optimización: Si el último hijo ya es un nodo de texto, concatenar para evitar duplicados.
                    if let Some(last_child) = parent_borrow.children.last_mut() {
                        let mut last_child_borrow = last_child.borrow_mut();
                        if let NodeData::Text { text: ref mut t } = last_child_borrow.data {
                            t.push_str(text);
                            continue;
                        }
                    }

                    let text_node = Node::new(NodeData::Text {
                        text: text.to_string(),
                    });
                    text_node.borrow_mut().parent = Some(Rc::downgrade(parent));
                    parent_borrow.children.push(text_node);
                }
                Token::Comment(text) => {
                    let comment_node = Node::new(NodeData::Comment {
                        text: text.to_string(),
                    });
                    let parent = stack.last().unwrap();
                    comment_node.borrow_mut().parent = Some(Rc::downgrade(parent));
                    parent.borrow_mut().children.push(comment_node);
                }
            }
        }

        DOMTree {
            root,
            dirty: Rc::new(RefCell::new(false)),
        }
    }

    /// Imprime en consola la estructura jerárquica del árbol DOM de forma visual.
    pub fn print(&self) {
        Self::print_node(&self.root, 0);
    }

    fn print_node(node: &Rc<RefCell<Node>>, depth: usize) {
        let indent = "  ".repeat(depth);
        let node_borrow = node.borrow();
        match &node_borrow.data {
            NodeData::Document => {
                println!("{}#document", indent);
            }
            NodeData::Element { name, attributes } => {
                let attrs: Vec<String> = attributes.iter().map(|(k, v)| format!("{}=\"{}\"", k, v)).collect();
                let attrs_str = if attrs.is_empty() {
                    "".to_string()
                } else {
                    format!(" {}", attrs.join(" "))
                };
                println!("{}<{}{}>", indent, name, attrs_str);
            }
            NodeData::Text { text } => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    println!("{}\"#text: {}\"", indent, trimmed);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_basic_tokenization() {
        let html = "<html><body><h1>Hola Mundo</h1></body></html>";
        let mut tokenizer = Tokenizer::new(html);

        assert_eq!(tokenizer.next(), Some(Token::StartTag { name: "html", self_closing: false, attributes: vec![] }));
        assert_eq!(tokenizer.next(), Some(Token::StartTag { name: "body", self_closing: false, attributes: vec![] }));
        assert_eq!(tokenizer.next(), Some(Token::StartTag { name: "h1", self_closing: false, attributes: vec![] }));
        assert_eq!(tokenizer.next(), Some(Token::Character("Hola Mundo")));
        assert_eq!(tokenizer.next(), Some(Token::EndTag { name: "h1" }));
        assert_eq!(tokenizer.next(), Some(Token::EndTag { name: "body" }));
        assert_eq!(tokenizer.next(), Some(Token::EndTag { name: "html" }));
        assert_eq!(tokenizer.next(), None);
    }

    #[test]
    fn test_attributes_parsing() {
        let html = "<div id=\"main\" class='container' disabled data-val=123>Texto</div>";
        let mut tokenizer = Tokenizer::new(html);

        assert_eq!(
            tokenizer.next(),
            Some(Token::StartTag {
                name: "div",
                self_closing: false,
                attributes: vec![
                    ("id", "main"),
                    ("class", "container"),
                    ("disabled", ""),
                    ("data-val", "123")
                ]
            })
        );
        assert_eq!(tokenizer.next(), Some(Token::Character("Texto")));
        assert_eq!(tokenizer.next(), Some(Token::EndTag { name: "div" }));
        assert_eq!(tokenizer.next(), None);
    }

    #[test]
    fn test_self_closing_tag() {
        let html = "<img src=\"logo.png\" />";
        let mut tokenizer = Tokenizer::new(html);

        assert_eq!(
            tokenizer.next(),
            Some(Token::StartTag {
                name: "img",
                self_closing: true,
                attributes: vec![("src", "logo.png")]
            })
        );
        assert_eq!(tokenizer.next(), None);
    }

    #[test]
    fn test_comments() {
        let html = "<!-- Esto es un comentario --><div><!--Unclosed comment";
        let mut tokenizer = Tokenizer::new(html);

        assert_eq!(tokenizer.next(), Some(Token::Comment(" Esto es un comentario ")));
        assert_eq!(tokenizer.next(), Some(Token::StartTag { name: "div", self_closing: false, attributes: vec![] }));
        assert_eq!(tokenizer.next(), Some(Token::Comment("Unclosed comment")));
        assert_eq!(tokenizer.next(), None);
    }

    #[test]
    fn test_mathematical_operators() {
        let html = "<span>a < b y b > c</span>";
        let mut tokenizer = Tokenizer::new(html);

        assert_eq!(tokenizer.next(), Some(Token::StartTag { name: "span", self_closing: false, attributes: vec![] }));
        assert_eq!(tokenizer.next(), Some(Token::Character("a < b y b > c")));
        assert_eq!(tokenizer.next(), Some(Token::EndTag { name: "span" }));
        assert_eq!(tokenizer.next(), None);
    }

    #[test]
    fn test_tag_end_in_quotes() {
        let html = "<div data-desc=\"un > en comillas\"></div>";
        let mut tokenizer = Tokenizer::new(html);

        assert_eq!(
            tokenizer.next(),
            Some(Token::StartTag {
                name: "div",
                self_closing: false,
                attributes: vec![("data-desc", "un > en comillas")]
            })
        );
        assert_eq!(tokenizer.next(), Some(Token::EndTag { name: "div" }));
        assert_eq!(tokenizer.next(), None);
    }

    #[test]
    fn test_dom_tree_basic() {
        let html = "<html><head><title>Test</title></head><body><h1>Hola</h1><!-- comentario --></body></html>";
        let dom = DOMTree::parse(html);
        
        // El nodo raíz debe ser de tipo Document
        assert!(matches!(dom.root.borrow().data, NodeData::Document));
        
        // Hijos de root: <html>
        let html_node = &dom.root.borrow().children[0];
        if let NodeData::Element { name, .. } = &html_node.borrow().data {
            assert_eq!(name, "html");
        } else {
            panic!("Expected html element");
        }

        // Hijos de html: <head> y <body>
        let head_node = &html_node.borrow().children[0];
        let body_node = &html_node.borrow().children[1];
        
        if let NodeData::Element { name, .. } = &head_node.borrow().data {
            assert_eq!(name, "head");
        } else {
            panic!("Expected head element");
        }
        
        if let NodeData::Element { name, .. } = &body_node.borrow().data {
            assert_eq!(name, "body");
        } else {
            panic!("Expected body element");
        }

        // Conexiones de padre mediante punteros débiles (Weak)
        let html_parent = html_node.borrow().parent.as_ref().unwrap().upgrade().unwrap();
        assert!(Rc::ptr_eq(&html_parent, &dom.root));
    }

    #[test]
    fn test_dom_tree_mismatched_tags() {
        let html = "<div><span>text</div>";
        let dom = DOMTree::parse(html);
        
        // Root -> div
        let div_node = &dom.root.borrow().children[0];
        // div -> span
        let span_node = &div_node.borrow().children[0];
        // span -> text
        let text_node = &span_node.borrow().children[0];
        
        if let NodeData::Text { text } = &text_node.borrow().data {
            assert_eq!(text, "text");
        } else {
            panic!("Expected text node");
        }
        
        // Imprimir árbol para verificar que el formateador visual funciona correctamente
        dom.print();
    }
}
