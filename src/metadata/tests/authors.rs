use super::*;

#[test]
fn raised_script_keeps_earlier_author() {
    let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
    let script = format!(
        r#"{{"@context":"https://schema.org","@graph":[{{"@type":"Person","name":"Jane Doe"}},{{"@type":"Article","author":"{deep}"}}]}}"#
    );
    let (document, result) = read_scripts(&[&script]);
    assert!(result.is_err());
    assert_eq!(document.author.as_deref(), Some("Jane Doe"));
}

#[test]
fn raised_entity_keeps_earlier_author() {
    let digits = "9".repeat(5000);
    let script = format!(
        r##"{{"@context":"https://schema.org","@type":"Article","author":["Jane Doe","&amp;#{digits};"]}}"##
    );
    let (document, result) = read_scripts(&[&script]);
    assert!(result.is_err());
    assert_eq!(document.author.as_deref(), Some("Jane Doe"));
}

#[test]
fn og_author_seeds_meta_authors() {
    assert_eq!(
        examine(r#"<meta property="og:author" content="Jane Doe"><meta name="author" content="John Smith">"#)
            .author
            .as_deref(),
        Some("Jane Doe; John Smith")
    );
    assert_eq!(
        examine(r#"<meta property="og:author" content="Jane Doe">"#)
            .author
            .as_deref(),
        Some("Jane Doe")
    );
}

#[test]
fn authors_across_scripts() {
    let scripts = ["Jo", "John Doe", "Jane Roe"].map(|name| {
        format!(r#"{{"@context":"https://schema.org","@type":"Person","name":"{name}"}}"#)
    });
    let refs: Vec<&str> = scripts.iter().map(String::as_str).collect();
    let (document, result) = read_scripts(&refs);
    assert!(result.is_ok());
    assert_eq!(document.author.as_deref(), Some("John Doe; Jane Roe"));
}
