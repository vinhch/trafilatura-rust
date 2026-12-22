use super::*;

// upstream: unit_tests.py::test_code_blocks
#[test]
fn test_code_blocks() {
    // D-1: upstream extracts with fast=False; the fast-mode output satisfies every assertion.
    // oracle: scripts/oracle.sh 'from parity.oracle_fast_unit import run; print(run("test_code_blocks"))' -> recorded in `tests/unit_tests/oracle_fast_cases.rs`
    let xml = Kw::zero().format(ApiFormat::Xml);
    let highlightjs = "<div class=\"s-prose js-post-body\" itemprop=\"text\">\n\
        <p>Code:</p>\n\
        <pre class=\"lang-sql s-code-block\"><code class=\"hljs language-sql\">code\n\n\
        <span class=\"hljs-keyword\">highlighted</span> more <span class=\"hljs-keyword\">code</span>\n\
        </code></pre>\n\
        </div>";
    let testresult = extract(highlightjs, &xml).unwrap();
    assert!(
        testresult.contains("<code rend=\"sql\">code\n\nhighlighted more code\n</code>"),
        "{testresult}"
    );
    assert!(!testresult.contains("quote"), "{testresult}");

    let github = r#"<div class="highlight highlight-source-shell notranslate position-relative overflow-auto" dir="auto"><pre>$ pip install PyGithub</pre><div class="zeroclipboard-container position-absolute right-0 top-0">
    <clipboard-copy aria-label="Copy" class="ClipboardButton btn js-clipboard-copy m-2 p-0 tooltipped-no-delay" data-copy-feedback="Copied!" data-tooltip-direction="w" value="$ pip install PyGithub" tabindex="0" role="button" style="display: inherit;">
      <svg aria-hidden="true" height="16" viewBox="0 0 16 16" version="1.1" width="16" data-view-component="true" class="octicon octicon-copy js-clipboard-copy-icon m-2">
    <path d="M0 6.75C0 5.784.784 5 1.75 5h1.5a.75.75 0 0 1 0 1.5h-1.5a.25.25 0 0 0-.25.25v7.5c0 .138.112.25.25.25h7.5a.25.25 0 0 0 .25-.25v-1.5a.75.75 0 0 1 1.5 0v1.5A1.75 1.75 0 0 1 9.25 16h-7.5A1.75 1.75 0 0 1 0 14.25Z"></path><path d="M5 1.75C5 .784 5.784 0 6.75 0h7.5C15.216 0 16 .784 16 1.75v7.5A1.75 1.75 0 0 1 14.25 11h-7.5A1.75 1.75 0 0 1 5 9.25Zm1.75-.25a.25.25 0 0 0-.25.25v7.5c0 .138.112.25.25.25h7.5a.25.25 0 0 0 .25-.25v-7.5a.25.25 0 0 0-.25-.25Z"></path>
</svg>
      <svg aria-hidden="true" height="16" viewBox="0 0 16 16" version="1.1" width="16" data-view-component="true" class="octicon octicon-check js-clipboard-check-icon color-fg-success d-none m-2">
    <path d="M13.78 4.22a.75.75 0 0 1 0 1.06l-7.25 7.25a.75.75 0 0 1-1.06 0L2.22 9.28a.751.751 0 0 1 .018-1.042.751.751 0 0 1 1.042-.018L6 10.94l6.72-6.72a.75.75 0 0 1 1.06 0Z"></path>
</svg>
    </clipboard-copy>
  </div></div>
    "#;
    let testresult = extract(github, &xml).unwrap();
    assert!(
        testresult.contains("<code>$ pip install PyGithub</code>"),
        "{testresult}"
    );
    assert!(!testresult.contains("quote"), "{testresult}");

    let inline_code = "<div><p>paragraph</p><p>here is <code>some</code> code</p></div>";
    let testresult = extract(inline_code, &xml).unwrap();
    assert!(testresult.contains("<code>some</code>"), "{testresult}");
    assert!(!testresult.contains("quote"), "{testresult}");

    let w3schools = r#"<div class="w3-example"><h3>Example</h3>
<p>Create a class named Person, use the __init__() function to assign values
for name and age:</p>
<div class="w3-code notranslate pythonHigh"><span class="pythoncolor" style="color:black"><span class="pythonnumbercolor" style="color:red">
</span>  <span class="pythonkeywordcolor" style="color:mediumblue">class</span> Person:<br>&nbsp; <span class="pythonkeywordcolor" style="color:mediumblue">def</span> __init__(self, name, age):<br>&nbsp;&nbsp;&nbsp; <span class="pythonnumbercolor" style="color:red">
</span>  self.name = name<br>&nbsp;&nbsp;&nbsp; self.age = age<br><br>p1 = Person(<span class="pythonstringcolor" style="color:brown">"John"</span>, <span class="pythonnumbercolor" style="color:red">
</span>  <span class="pythonnumbercolor" style="color:red">36</span>)<br><span class="pythonnumbercolor" style="color:red">
</span>  <br><span class="pythonkeywordcolor" style="color:mediumblue">print</span>(p1.name)<br><span class="pythonkeywordcolor" style="color:mediumblue">print</span>(p1.age) </span></div>
</div>"#;
    let testresult = extract(w3schools, &xml).unwrap();
    let expected = "<code>\n  class Person:<lb/>\u{a0} def __init__(self, name, age):<lb/>\u{a0}\u{a0}\u{a0} \n  self.name = name<lb/>\u{a0}\u{a0}\u{a0} self.age = age<lb/><lb/>p1 = Person(\"John\", \n  36)<lb/>\n  <lb/>print(p1.name)<lb/>print(p1.age) </code>";
    assert!(testresult.contains(expected), "{testresult}");
    assert!(!testresult.contains("quote"), "{testresult}");

    let pip = "<div><p>Code:</p>\n<pre lang=\"python3\"><span class=\"kn\">import</span> <span class=\"nn\">openai</span>\n<span class=\"kn\">from</span> <span class=\"nn\">openai_function_call</span> <span class=\"kn\">import</span> <span class=\"n\">openai_function</span></pre></div>";
    let expected = "<code rend=\"python3\">import openai\nfrom openai_function_call import openai_function</code>";
    let testresult = extract(pip, &xml).unwrap();
    assert!(testresult.contains(expected), "{testresult}");
    assert!(!testresult.contains("quote"), "{testresult}");

    let medium_js = "<div><p>Code:</p>\n    <pre class=\"lw lx ly lz ma nq nr ns bo nt ba bj\"><span id=\"fe48\" class=\"nu mo ev nr b bf nv nw l nx ny\" data-selectable-paragraph=\"\"><span class=\"hljs-keyword\">import</span> openai_function<br><br><span class=\"hljs-meta\">@openai_function</span></span></pre>";
    let expected = "<code>import openai_function<lb/><lb/>@openai_function</code>";
    let testresult = extract(medium_js, &xml).unwrap();
    assert!(testresult.contains(expected), "{testresult}");
    assert!(!testresult.contains("quote"), "{testresult}");

    let medium_ssr = "<div><p>Code:</p>\n    <pre class=\"lw lx ly lz ma nq nr ns bo nt ba bj\"><span id=\"fe48\" class=\"nu mo ev nr b bf nv nw l nx ny\">import openai_function<br><br>@openai_function<br>def sum(a:int, b:int):<br>  &quot;&quot;&quot;Sum description adds a + b&quot;&quot;&quot;</span></pre>";
    let expected = "<code>import openai_function<lb/><lb/>@openai_function<lb/>def sum(a:int, b:int):<lb/>  \"\"\"Sum description adds a + b\"\"\"</code>";
    let testresult = extract(medium_ssr, &xml).unwrap();
    assert!(testresult.contains(expected), "{testresult}");
    assert!(!testresult.contains("quote"), "{testresult}");

    // Python-Markdown's codehilite extension wraps Pygments output in div.codehilite
    let codehilite = "<div><p>Code:</p>\n\
        <div class=\"codehilite\"><pre><span class=\"kn\">import</span> <span class=\"nn\">os</span>\n\
        <span class=\"n\">base_dir</span> <span class=\"o\">=</span> <span class=\"n\">os</span><span class=\"o\">.</span><span class=\"n\">getcwd</span><span class=\"p\">()</span></pre></div></div>";
    let testresult = extract(codehilite, &xml).unwrap();
    assert!(
        testresult.contains("<code>import os\nbase_dir = os.getcwd()</code>"),
        "{testresult}"
    );
    assert!(!testresult.contains("quote"), "{testresult}");
    let markdown = extract(codehilite, &Kw::zero().format(ApiFormat::Markdown)).unwrap();
    assert!(markdown.contains("base_dir = os.getcwd()"), "{markdown}");

    let code_el = "<div><p>Code:</p>\n    <pre><code><span>my code</span></code></pre>";
    let expected = "<code>my code</code>";
    let testresult = extract(code_el, &xml).unwrap();
    assert!(testresult.contains(expected), "{testresult}");
    assert!(!testresult.contains("quote"), "{testresult}");

    // blockquote with surrounding text/tail must not be misdetected as a highlightjs code block
    let bq_text = "<html><body><article><blockquote>see <code>x</code> above</blockquote></article></body></html>";
    assert!(extract(bq_text, &xml).unwrap().contains("<quote>"));
    let bq_tail =
        "<html><body><article><blockquote><code>x</code> tail</blockquote></article></body></html>";
    assert!(extract(bq_tail, &xml).unwrap().contains("<quote>"));

    // explicit language hints are kept and become the markdown fence info string
    let markdown = Kw::zero().format(ApiFormat::Markdown);
    let in_div = |block: &str| format!("<div><p>Code:</p>\n{block}</div>");
    let labeled =
        in_div("<pre><code class=\"language-python\">import os\nprint(os.getcwd())</code></pre>");
    let fenced = "```python\nimport os\nprint(os.getcwd())\n```";
    let rendition = "<code rend=\"python\">import os\nprint(os.getcwd())</code>";
    let testresult = extract(&labeled, &markdown).unwrap();
    assert!(testresult.contains(fenced), "{testresult}");
    let testresult = extract(&labeled, &xml).unwrap();
    assert!(testresult.contains(rendition), "{testresult}");
    let testresult = extract(&labeled, &Kw::zero().format(ApiFormat::XmlTei)).unwrap();
    assert!(testresult.contains(rendition), "{testresult}");
    // the hint can also sit on the pre element
    let labeled_pre =
        in_div("<pre class=\"language-python\"><code>import os\nprint(os.getcwd())</code></pre>");
    let testresult = extract(&labeled_pre, &markdown).unwrap();
    assert!(testresult.contains(fenced), "{testresult}");
    // a payload with backtick runs keeps the widened fence and gains the info string
    let nested = in_div("<pre><code class=\"language-python\">a = 1\n```\nb = 2\n</code></pre>");
    let testresult = extract(&nested, &markdown).unwrap();
    assert!(
        testresult.contains("````python\na = 1\n```\nb = 2\n````"),
        "{testresult}"
    );
    // no hint: bare fence, no language is invented
    let unlabeled = in_div("<pre><code>import os\nprint(os.getcwd())</code></pre>");
    let testresult = extract(&unlabeled, &markdown).unwrap();
    assert!(
        testresult.contains("```\nimport os\nprint(os.getcwd())\n```"),
        "{testresult}"
    );
    let testresult = extract(&unlabeled, &xml).unwrap();
    assert!(
        testresult.contains("<code>import os\nprint(os.getcwd())</code>"),
        "{testresult}"
    );
    // a language-* class comes first, lang usually names a natural language
    let hinted = in_div(
        "<pre lang=\"en\"><code class=\"language-python\">import os\nprint(os.getcwd())</code></pre>",
    );
    let testresult = extract(&hinted, &markdown).unwrap();
    assert!(testresult.contains(fenced), "{testresult}");
    // lang on a blockquote is a natural language: an embedded tweet stays a quote
    let tweet = "<div><p>Before the tweet.</p>\n<blockquote class=\"twitter-tweet\" lang=\"en\">Hello world, this is a tweet.<br>&mdash; Someone (@someone)</blockquote>\n<p>After the tweet.</p></div>";
    let testresult = extract(tweet, &xml).unwrap();
    assert!(testresult.contains("<quote>"), "{testresult}");
    assert!(!testresult.contains("<code"), "{testresult}");
    let testresult = extract(tweet, &markdown).unwrap();
    assert!(!testresult.contains('`'), "{testresult}");
    // both sources are checked with one pattern before a value reaches the fence line
    for markup in [
        "<pre lang=\"py\nthon\"><code>",
        "<pre class=\"language-*\"><code class=\"language-*\">",
        "<pre><code rend=\"a\nb\">",
    ] {
        let unusable = in_div(&format!(
            "{markup}import os\nprint(os.getcwd())</code></pre>"
        ));
        let testresult = extract(&unusable, &markdown).unwrap();
        assert!(
            testresult.contains("```\nimport os\nprint(os.getcwd())\n```"),
            "{markup}: {testresult}"
        );
        let testresult = extract(&unusable, &xml).unwrap();
        assert!(
            testresult.contains("<code>import os\nprint(os.getcwd())</code>"),
            "{markup}: {testresult}"
        );
    }
    // lang stays the fallback when the class names no usable language
    let fallback = in_div(
        "<pre lang=\"python\"><code class=\"language-*\">import os\nprint(os.getcwd())</code></pre>",
    );
    let testresult = extract(&fallback, &markdown).unwrap();
    assert!(testresult.contains(fenced), "{testresult}");
    // every code element of the block carries the hint: a doubly nested block gets a labeled fence
    let doubly_nested = in_div(
        "<pre><code class=\"language-python\"><code class=\"font-mono\">import os\nprint(os.getcwd())</code></code></pre>",
    );
    let testresult = extract(&doubly_nested, &markdown).unwrap();
    assert!(testresult.contains(fenced), "{testresult}");
    let testresult = extract(&doubly_nested, &xml).unwrap();
    assert!(testresult.contains(rendition), "{testresult}");
}

// upstream: main_extractor.py::code_block_language
// D-1: upstream extracts with fast=False; the fast-mode output is the same.
#[test]
fn code_language_word_class_matches_python() {
    let markdown = Kw::zero().format(ApiFormat::Markdown);
    // Python's \w takes a superscript two (isalnum) and refuses a combining mark.
    // oracle: scripts/oracle.sh extract('<div><p>Code:</p>\n<pre lang="c\u00b2"><code>a\nb</code></pre></div>', config=ZERO_CONFIG, output_format="markdown", fast=True) == 'Code:\n\n```c\xb2\na\nb\n```'
    // oracle: the same with lang "e\u0301" == 'Code:\n\n```\na\nb\n```'
    for (lang, expected) in [
        ("c\u{b2}", "Code:\n\n```c\u{b2}\na\nb\n```"),
        ("c\u{b2}x", "Code:\n\n```c\u{b2}x\na\nb\n```"),
        ("e\u{301}", "Code:\n\n```\na\nb\n```"),
        ("e\u{301}x", "Code:\n\n```\na\nb\n```"),
    ] {
        let html = format!("<div><p>Code:</p>\n<pre lang=\"{lang}\"><code>a\nb</code></pre></div>");
        assert_eq!(
            extract(&html, &markdown).as_deref(),
            Some(expected),
            "{lang:?}"
        );
    }
}
