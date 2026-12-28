//! `clean_attributes` against upstream's `XML_VALID_ATTRS` whitelist.

use super::xml;
use crate::cancel::Call;
use crate::dom::dump;
use crate::dom::{ParseLimits, parse_fragment};
use crate::xml::control::clean_attributes;

#[test]
fn clean_attributes_drops_an_empty_code_language() {
    // oracle: scripts/oracle.sh 'from trafilatura import xml as x; from lxml.etree import fromstring, tostring; print(ascii(tostring(x.clean_attributes(fromstring("<main><code rend=\"\">y</code><code rend=\"rust\" class=\"c\">z</code></main>"))).decode()))'
    //   prints '<main><code>y</code><code rend="rust">z</code></main>'
    let mut tree =
        xml("<main><code rend=\"\">y</code><code rend=\"rust\" class=\"c\">z</code></main>");
    let root = tree.root();
    clean_attributes(&mut tree, root, &Call::default()).unwrap();
    assert_eq!(
        dump(&tree),
        concat!(
            "main\n",
            "  code\n",
            "    #text \"y\"\n",
            "  code rend=\"rust\"\n",
            "    #text \"z\"\n",
        )
    );
}

// oracle: scripts/oracle.sh on this source with xml.clean_attributes: list rend, graphic alt src title, ref target,
// cell role, code rend; every other attribute and the attributes of p are gone
#[test]
fn clean_attributes_keeps_only_valid_attributes_on_with_attributes_tags() {
    let mut tree = xml(
        "<main><list class=\"a\" rend=\"ol\" id=\"z\"><item class=\"k\" value=\"3\">x</item></list>\
         <graphic src=\"p.jpg\" alt=\"a\" title=\"t\" width=\"9\"/>\
         <ref target=\"/u\" class=\"q\" rel=\"nofollow\">l</ref>\
         <cell role=\"head\" colspan=\"2\"/>\
         <code rend=\"rust\" class=\"c\">y</code><p class=\"p\" rend=\"x\">z</p></main>",
    );
    let root = tree.root();
    clean_attributes(&mut tree, root, &Call::default()).unwrap();
    assert_eq!(
        dump(&tree),
        concat!(
            "main\n",
            "  list rend=\"ol\"\n",
            "    item\n",
            "      #text \"x\"\n",
            "  graphic alt=\"a\" src=\"p.jpg\" title=\"t\"\n",
            "  ref target=\"/u\"\n",
            "    #text \"l\"\n",
            "  cell role=\"head\"\n",
            "  code rend=\"rust\"\n",
            "    #text \"y\"\n",
            "  p\n",
            "    #text \"z\"\n",
        )
    );
}

#[test]
fn clean_attributes_serializes_a_kept_valueless_attribute_unchanged() {
    // `alt` has no value and is kept: the XML method writes it with an empty one
    let mut tree = parse_fragment(
        r#"<div><img alt src="a.jpg" class="c"></div>"#,
        &ParseLimits::default(),
        &Call::default(),
    )
    .unwrap();
    let div = tree.children(tree.root()).next().unwrap();
    let image = tree.children(div).next().unwrap();
    tree.set_name(image, "graphic");
    clean_attributes(&mut tree, div, &Call::default()).unwrap();
    assert_eq!(
        tree.tostring(div, false, false),
        r#"<div><graphic alt="" src="a.jpg"/></div>"#
    );
}
