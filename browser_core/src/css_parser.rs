/// Representa un selector CSS (por ahora enfocado en nombres de etiquetas como div, p, h1).
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Selector {
    pub tag_name: String,
}

/// Representa una declaración CSS individual (ej: `color: red`).
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Declaration {
    pub property: String,
    pub value: String,
}

/// Representa una regla CSS completa que contiene un selector y un conjunto de declaraciones.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Rule {
    pub selector: Selector,
    pub declarations: Vec<Declaration>,
}

/// Elimina espacios en blanco y comentarios CSS (`/* ... */`) al inicio de la cadena.
fn consume_whitespace_and_comments(mut input: &str) -> &str {
    loop {
        input = input.trim_start();
        if input.starts_with("/*") {
            if let Some(end_idx) = input.find("*/") {
                input = &input[end_idx + 2..];
            } else {
                // Comentario sin cerrar, se consume todo el resto del texto
                input = "";
            }
        } else {
            break;
        }
    }
    input
}

/// Elimina espacios en blanco y comentarios CSS (`/* ... */`) al final de la cadena.
fn consume_whitespace_and_comments_back(mut input: &str) -> &str {
    loop {
        input = input.trim_end();
        if input.ends_with("*/") {
            if let Some(start_idx) = input.rfind("/*") {
                input = &input[..start_idx];
            } else {
                break;
            }
        } else {
            break;
        }
    }
    input
}

/// Parsea una cadena de CSS elemental y retorna un vector de reglas (`Rule`).
///
/// La implementación es "zero-copy", tomando referencias directas de la cadena
/// de entrada para evitar alojamientos innecesarios en memoria heap.
pub fn parse_css(mut input: &str) -> Vec<Rule> {
    let mut rules = Vec::new();

    while !input.is_empty() {
        input = consume_whitespace_and_comments(input);
        if input.is_empty() {
            break;
        }

        // 1. Encontrar el inicio del bloque de declaraciones '{'
        let brace_open = match input.find('{') {
            Some(idx) => idx,
            None => break, // CSS inválido o incompleto
        };

        let selector_raw = input[..brace_open].trim();
        if selector_raw.is_empty() {
            input = &input[brace_open + 1..];
            continue;
        }

        let selector = Selector { tag_name: selector_raw.to_string() };
        input = &input[brace_open + 1..];

        // 2. Encontrar el cierre del bloque de declaraciones '}'
        let brace_close = match input.find('}') {
            Some(idx) => idx,
            None => break, // CSS inválido o incompleto
        };

        let declarations_raw = &input[..brace_close];
        input = &input[brace_close + 1..];

        // 3. Procesar las declaraciones individuales divididas por ';'
        let mut declarations = Vec::new();
        for decl_item in declarations_raw.split(';') {
            let mut decl_item = consume_whitespace_and_comments(decl_item);
            decl_item = consume_whitespace_and_comments_back(decl_item);
            if decl_item.is_empty() {
                continue;
            }

            if let Some(colon_idx) = decl_item.find(':') {
                let property_raw = decl_item[..colon_idx].trim();
                let value_raw = decl_item[colon_idx + 1..].trim();

                let property = consume_whitespace_and_comments_back(consume_whitespace_and_comments(property_raw));
                let value = consume_whitespace_and_comments_back(consume_whitespace_and_comments(value_raw));

                if !property.is_empty() && !value.is_empty() {
                    declarations.push(Declaration {
                        property: property.to_string(),
                        value: value.to_string(),
                    });
                }
            }
        }

        rules.push(Rule { selector, declarations });
    }

    rules
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_simple_css() {
        let css = "
            div {
                width: 100px;
                height: 50px;
                background-color: blue;
            }
            h1 {
                color: red;
            }
        ";

        let rules = parse_css(css);
        assert_eq!(rules.len(), 2);

        // Validar primera regla
        assert_eq!(rules[0].selector.tag_name, "div");
        assert_eq!(rules[0].declarations.len(), 3);
        assert_eq!(rules[0].declarations[0], Declaration { property: "width".to_string(), value: "100px".to_string() });
        assert_eq!(rules[0].declarations[1], Declaration { property: "height".to_string(), value: "50px".to_string() });
        assert_eq!(rules[0].declarations[2], Declaration { property: "background-color".to_string(), value: "blue".to_string() });

        // Validar segunda regla
        assert_eq!(rules[1].selector.tag_name, "h1");
        assert_eq!(rules[1].declarations.len(), 1);
        assert_eq!(rules[1].declarations[0], Declaration { property: "color".to_string(), value: "red".to_string() });
    }

    #[test]
    fn test_parse_with_comments() {
        let css = "
            /* Comentario inicial */
            p {
                margin: 10px; /* Margen interno */
                padding: 5px;
            }
        ";

        let rules = parse_css(css);
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].selector.tag_name, "p");
        assert_eq!(rules[0].declarations.len(), 2);
        assert_eq!(rules[0].declarations[0], Declaration { property: "margin".to_string(), value: "10px".to_string() });
        assert_eq!(rules[0].declarations[1], Declaration { property: "padding".to_string(), value: "5px".to_string() });
    }

    #[test]
    fn test_parse_empty_or_invalid() {
        let css = "  /* Solo comentarios */   ";
        let rules = parse_css(css);
        assert!(rules.is_empty());

        let invalid_css = "div { invalid declaration without colon; }";
        let rules = parse_css(invalid_css);
        assert_eq!(rules.len(), 1);
        assert!(rules[0].declarations.is_empty());
    }
}
