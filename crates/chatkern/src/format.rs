//! Formatierte Nachrichten.
//!
//! Fremdes HTML wird im Kern in eine feste Struktur übersetzt; die Oberfläche
//! erhält nur bekannte Elemente und Text, nie HTML. Was nicht hineinpasst,
//! erscheint als Text oder entfällt. Eigene Nachrichten schreibt man in
//! Markdown.

use matrix_sdk::ruma::html::{Children, Html, NodeData};
use matrix_sdk::ruma::{MatrixToUri, OwnedUserId, matrix_uri::MatrixId};
use pulldown_cmark::{CowStr, Event, LinkType, Options, Parser, Tag, TagEnd};
use pulldown_cmark::{TextMergeStream, html::push_html};
use serde::Serialize;
use url::Url;

use crate::text;

/// Tiefer verschachtelt oder umfangreicher: Es erscheint der einfache Text.
const MAX_DEPTH: usize = 30;
const MAX_NODES: usize = 5_000;
/// Stapel der Threads, auf denen das Matrix-SDK läuft. Es liest fremdes HTML
/// rekursiv; eine Nachricht aus 64 KiB ineinander geschachtelten Elementen
/// sprengt die üblichen 2 MiB und würde die App beenden.
pub const STACK: usize = 32 * 1024 * 1024;
const MAX_LANG: usize = 30;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Node {
    Text(String),
    Element(Element),
}

/// Ein Element aus fester Auswahl; `t` ist sein Name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Element {
    pub t: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub c: Vec<Node>,
    /// Codeblock: unveränderter Text und Sprache.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    /// Link: geprüfte Web-Adresse und Nummer zum Öffnen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub n: Option<usize>,
    /// Erwähnung: Matrix-Adresse der Person. Der angezeigte Name ist fremder
    /// Text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Erste Nummer einer Liste.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<u32>,
}

impl Element {
    fn block(&self) -> bool {
        !matches!(
            self.t,
            "strong" | "em" | "s" | "u" | "code" | "a" | "mention" | "br" | "sub" | "sup"
        )
    }
}

fn block(n: Option<&Node>) -> bool {
    matches!(n, Some(Node::Element(e)) if e.block())
}

/// Element der Anzeige zu einem HTML-Namen. `None`: Nur der Inhalt zählt.
fn known(name: &str) -> Option<&'static str> {
    Some(match name {
        "p" | "div" => "p",
        "strong" | "b" => "strong",
        "em" | "i" => "em",
        "s" | "del" | "strike" => "s",
        "u" | "ins" => "u",
        "code" | "tt" => "code",
        "sub" => "sub",
        "sup" => "sup",
        "br" => "br",
        "hr" => "hr",
        "blockquote" => "blockquote",
        "ul" => "ul",
        "ol" => "ol",
        "li" => "li",
        "h1" => "h1",
        "h2" => "h2",
        "h3" => "h3",
        "h4" => "h4",
        "h5" => "h5",
        "h6" => "h6",
        "table" => "table",
        "thead" => "thead",
        "tbody" => "tbody",
        "tr" => "tr",
        "th" => "th",
        "td" => "td",
        _ => return None,
    })
}

struct Reader {
    nodes: usize,
    links: usize,
    chars: usize,
    /// Web-Adressen im Text erkennen.
    find_links: bool,
}

/// Übersetzt HTML. `None`: zu groß oder zu tief.
fn read(html: &str, find_links: bool) -> Option<Vec<Node>> {
    // Vor dem Einlesen, das sonst beliebig tief schachtelt.
    if html.matches('<').count() > MAX_NODES {
        return None;
    }
    let mut r = Reader {
        nodes: 0,
        links: 0,
        chars: 0,
        find_links,
    };
    r.children(Html::parse(html).children(), 0)
}

impl Reader {
    fn children(&mut self, list: Children, depth: usize) -> Option<Vec<Node>> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut out: Vec<Node> = Vec::new();
        for n in list {
            self.nodes += 1;
            if self.nodes > MAX_NODES {
                return None;
            }
            match n.data() {
                NodeData::Text(t) => {
                    let t = text::clean(&t.borrow()).replace(['\n', '\t'], " ");
                    self.text(t, &mut out)?;
                }
                NodeData::Element(e) => {
                    let name: &str = &e.name.local;
                    let attr = |k: &str| {
                        let a = e.attrs.borrow();
                        a.iter()
                            .find(|a| &*a.name.local == k)
                            .map(|a| a.value.to_string())
                    };
                    match name {
                        // Zitat einer Antwort (alte Clients); die App zeigt es selbst.
                        "mx-reply" | "script" | "style" | "title" | "template" => {}
                        "pre" => out.push(self.code(n.children(), depth)?),
                        "img" => {
                            let alt = attr("alt").or_else(|| attr("title")).unwrap_or_default();
                            self.text(text::name(&alt), &mut out)?;
                        }
                        "a" => {
                            let href = attr("href");
                            let user = href.as_deref().and_then(mentioned);
                            let href = href.and_then(|h| web(&h));
                            let find = std::mem::replace(&mut self.find_links, false);
                            let c = self.children(n.children(), depth + 1)?;
                            self.find_links = find;
                            match href {
                                Some(_) if user.is_some() => {
                                    out.push(Node::Element(Element {
                                        t: "mention",
                                        c: match c.is_empty() {
                                            true => user.iter().cloned().map(Node::Text).collect(),
                                            false => c,
                                        },
                                        id: user,
                                        ..Element::default()
                                    }));
                                }
                                Some(href) if !c.is_empty() => out.push(self.link(href, c)),
                                _ => out.extend(c),
                            }
                        }
                        name => {
                            let find = self.find_links;
                            self.find_links &= name != "code";
                            let c = self.children(n.children(), depth + 1)?;
                            self.find_links = find;
                            match known(name) {
                                Some(t) if !c.is_empty() || matches!(t, "br" | "hr" | "td") => {
                                    out.push(Node::Element(Element {
                                        t,
                                        start: attr("start")
                                            .filter(|_| t == "ol")
                                            .and_then(|s| s.parse().ok()),
                                        c,
                                        ..Element::default()
                                    }));
                                }
                                Some(_) => {}
                                None => out.extend(c),
                            }
                        }
                    }
                }
                NodeData::Document | NodeData::Other => {}
            }
        }
        // Leerraum zwischen Absätzen gehört nicht zum Text.
        let keep: Vec<bool> = (0..out.len())
            .map(|i| match &out[i] {
                Node::Text(t) if t.trim().is_empty() => {
                    !block(i.checked_sub(1).and_then(|i| out.get(i))) && !block(out.get(i + 1))
                }
                _ => true,
            })
            .collect();
        let mut keep = keep.into_iter();
        out.retain(|_| keep.next().unwrap_or(true));
        Some(out)
    }

    fn count(&mut self, t: &str) -> Option<()> {
        self.chars += t.chars().count();
        (self.chars <= text::MAX_BODY).then_some(())
    }

    fn text(&mut self, t: String, out: &mut Vec<Node>) -> Option<()> {
        self.count(&t)?;
        if !self.find_links {
            push(out, &t);
            return Some(());
        }
        let mut rest = t.as_str();
        while let Some(at) = ["https://", "http://"]
            .iter()
            .filter_map(|p| rest.find(p))
            .min()
        {
            let end = rest[at..]
                .find(|c: char| c.is_whitespace() || "<>\"„“".contains(c))
                .map_or(rest.len(), |n| at + n);
            let mut url = rest[at..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '\'']);
            // „(siehe https://…)“: Die Klammer gehört zum Satz.
            let open = url.matches('(').count();
            let extra = url.matches(')').count().saturating_sub(open);
            let last = url.len() - url.trim_end_matches(')').len();
            url = &url[..url.len() - extra.min(last)];
            let end = at + url.len();
            match web(url) {
                Some(href) => {
                    push(out, &rest[..at]);
                    let l = self.link(href, vec![Node::Text(url.to_owned())]);
                    out.push(l);
                    self.nodes += 1;
                }
                None => push(out, &rest[..end]),
            }
            rest = &rest[end..];
        }
        push(out, rest);
        Some(())
    }

    fn link(&mut self, href: String, c: Vec<Node>) -> Node {
        self.links += 1;
        Node::Element(Element {
            t: "a",
            c,
            href: Some(href),
            n: Some(self.links),
            ..Element::default()
        })
    }

    fn code(&mut self, list: Children, depth: usize) -> Option<Node> {
        let mut lang = None;
        let mut code = String::new();
        self.raw(list, depth, &mut lang, &mut code)?;
        self.count(&code)?;
        if code.ends_with('\n') {
            code.pop();
        }
        Some(Node::Element(Element {
            t: "pre",
            code: Some(code),
            lang,
            ..Element::default()
        }))
    }

    /// Text eines Codeblocks samt Zeilen und Einrückung.
    fn raw(
        &mut self,
        list: Children,
        depth: usize,
        lang: &mut Option<String>,
        out: &mut String,
    ) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        for n in list {
            self.nodes += 1;
            if self.nodes > MAX_NODES {
                return None;
            }
            if let Some(t) = n.as_text() {
                out.push_str(&text::clean(&t.borrow()));
            } else if let Some(e) = n.as_element() {
                match &*e.name.local {
                    "br" => out.push('\n'),
                    "code" if lang.is_none() => {
                        let a = e.attrs.borrow();
                        *lang = a
                            .iter()
                            .find(|a| &*a.name.local == "class")
                            .and_then(|a| {
                                a.value
                                    .split_whitespace()
                                    .find_map(|c| c.strip_prefix("language-"))
                                    .map(language)
                            })
                            .filter(|l| !l.is_empty());
                    }
                    _ => {}
                }
                self.raw(n.children(), depth + 1, lang, out)?;
            }
        }
        Some(())
    }
}

fn push(out: &mut Vec<Node>, t: &str) {
    match out.last_mut() {
        _ if t.is_empty() => {}
        Some(Node::Text(last)) => last.push_str(t),
        _ => out.push(Node::Text(t.to_owned())),
    }
}

fn language(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || "+-#._".contains(*c))
        .take(MAX_LANG)
        .collect()
}

/// Web-Adresse in der Form, in der sie der Browser erhält: ohne Zugangsdaten,
/// fremde Schriften im Namen des Servers als `xn--`.
fn web(s: &str) -> Option<String> {
    let u = Url::parse(s.trim()).ok()?;
    let ok = matches!(u.scheme(), "https" | "http")
        && u.has_host()
        && u.username().is_empty()
        && u.password().is_none();
    ok.then(|| u.to_string())
}

/// Person hinter einem `matrix.to`-Link, wie ihn Matrix für Erwähnungen nutzt.
fn mentioned(href: &str) -> Option<String> {
    match MatrixToUri::parse(href).ok()?.id() {
        MatrixId::User(id) => Some(id.to_string()),
        _ => None,
    }
}

/// Hat der Text mehr als Absätze und Zeilen?
fn formatted(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| match n {
        Node::Text(_) => false,
        Node::Element(e) => !matches!(e.t, "p" | "br") || formatted(&e.c),
    })
}

/// Inhalt für die Anzeige. `None`: Der einfache Text genügt.
pub(crate) fn content(body: &str, html: Option<&str>) -> Option<Vec<Node>> {
    if let Some(nodes) = html.and_then(|h| read(h, true)).filter(|n| formatted(n)) {
        return Some(nodes);
    }
    // Einfacher Text: nur Web-Adressen erkennen.
    let body = text::body(body);
    let mut r = Reader {
        nodes: 0,
        links: 0,
        chars: 0,
        find_links: true,
    };
    let mut out = Vec::new();
    r.text(body, &mut out)?;
    (r.links > 0 && r.links < MAX_NODES).then_some(out)
}

/// Adresse des Links `n`.
pub(crate) fn link(nodes: &[Node], n: usize) -> Option<&str> {
    nodes.iter().find_map(|x| match x {
        Node::Element(e) if e.n == Some(n) => e.href.as_deref(),
        Node::Element(e) => link(&e.c, n),
        Node::Text(_) => None,
    })
}

/// Wen eine Nachricht erwähnen kann: Schreibweise im Text (`@Name` oder die
/// Adresse) und die Person. `None` steht für alle im Raum.
pub(crate) type Names = [(String, Option<OwnedUserId>)];

/// Eigene Nachricht, wie sie hinausgeht.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Outgoing {
    /// `None`: Der Text enthält keine Formatierung.
    pub html: Option<String>,
    pub users: Vec<OwnedUserId>,
    pub room: bool,
}

/// Nächste Erwähnung in `t`: Beginn, Ende und Person. Bei mehreren passenden
/// Namen gilt der längste.
fn find<'a>(t: &str, names: &'a Names) -> Option<(usize, usize, &'a Option<OwnedUserId>)> {
    t.match_indices('@').find_map(|(at, _)| {
        // `erika@example.org` ist keine Erwähnung.
        if t[..at]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
        {
            return None;
        }
        names
            .iter()
            .filter(|(n, _)| {
                t[at..]
                    .strip_prefix(n.as_str())
                    .is_some_and(|r| !r.starts_with(char::is_alphanumeric))
            })
            .max_by_key(|(n, _)| n.len())
            .map(|(n, who)| (at, at + n.len(), who))
    })
}

/// Markdown zu HTML, dazu die Erwähnungen außerhalb von Code und Links. HTML
/// im Text bleibt Text.
pub(crate) fn markdown(s: &str, names: &Names) -> Option<Outgoing> {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    let events = Parser::new_ext(s, options).map(|e| match e {
        Event::SoftBreak => Event::HardBreak,
        Event::Html(t) | Event::InlineHtml(t) => Event::Text(t),
        e => e,
    });
    let mut out = Outgoing::default();
    let mut list: Vec<Event<'_>> = Vec::new();
    // In Codeblöcken und Links wird nicht gesucht.
    let mut inside = 0_usize;
    for e in TextMergeStream::new(events) {
        match &e {
            Event::Start(Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. }) => inside += 1,
            Event::End(TagEnd::CodeBlock | TagEnd::Link | TagEnd::Image) => inside -= 1,
            Event::Text(t) if inside == 0 => {
                let mut rest: &str = t;
                while let Some((from, to, who)) = find(rest, names) {
                    let name = CowStr::from(rest[from..to].to_owned());
                    list.push(Event::Text(rest[..from].to_owned().into()));
                    match who {
                        Some(id) => {
                            list.push(Event::Start(Tag::Link {
                                link_type: LinkType::Inline,
                                dest_url: id.matrix_to_uri().to_string().into(),
                                title: "".into(),
                                id: "".into(),
                            }));
                            list.push(Event::Text(name));
                            list.push(Event::End(TagEnd::Link));
                            if !out.users.contains(id) {
                                out.users.push(id.clone());
                            }
                        }
                        None => {
                            list.push(Event::Text(name));
                            out.room = true;
                        }
                    }
                    rest = &rest[to..];
                }
                list.push(Event::Text(rest.to_owned().into()));
                continue;
            }
            _ => {}
        }
        list.push(e);
    }
    let mut html = String::new();
    push_html(&mut html, list.into_iter());
    out.html = formatted(&read(&html, false)?).then_some(html);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn html_of(s: &str) -> Option<String> {
        markdown(s, &[]).and_then(|o| o.html)
    }

    fn json(html: &str) -> String {
        serde_json::to_string(&read(html, true).unwrap()).unwrap()
    }

    #[test]
    fn markdown_wird_zu_bekannten_elementen() {
        let html = html_of("# Titel\n\nEin **fetter** Satz\n\n```rust\nfn a() {\n    1 < 2\n}\n```\n\n1. eins\n2. zwei").unwrap();
        assert_eq!(
            json(&html),
            r#"[{"t":"h1","c":["Titel"]},{"t":"p","c":["Ein ",{"t":"strong","c":["fetter"]}," Satz"]},{"t":"pre","code":"fn a() {\n    1 < 2\n}","lang":"rust"},{"t":"ol","c":[{"t":"li","c":["eins"]},{"t":"li","c":["zwei"]}]}]"#
        );
        let table = html_of("|a|b|\n|-|-|\n|1||").unwrap();
        assert!(json(&table).contains(r#""td""#));
    }

    #[test]
    fn klammern_am_ende_einer_adresse() {
        let href = |s: &str| {
            let mut r = Reader {
                nodes: 0,
                links: 0,
                chars: 0,
                find_links: true,
            };
            let mut out = Vec::new();
            r.text(s.to_owned(), &mut out).unwrap();
            out.iter().find_map(|n| match n {
                Node::Element(e) => e.href.clone(),
                Node::Text(_) => None,
            })
        };
        let is = |s: &str, want: &str| assert_eq!(href(s).as_deref(), Some(want), "{s}");
        is("(siehe https://a.example/b)", "https://a.example/b");
        is("https://a.example/b_(c)", "https://a.example/b_(c)");
        is("(https://a.example/b_(c)))", "https://a.example/b_(c)");
        // Eine Nachricht aus lauter Klammern hielt die Anzeige früher auf.
        let start = std::time::Instant::now();
        is(
            &format!("https://a.example/{}", ")".repeat(19_000)),
            "https://a.example/",
        );
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn ohne_formatierung_bleibt_es_einfacher_text() {
        for s in [
            "Hallo",
            "a\nb\n\nc",
            "1 < 2 & 3",
            "a <b>nicht fett</b>",
            "<script>x</script>",
            "https://example.org/a_b_c",
        ] {
            assert_eq!(html_of(s), None, "{s}");
        }
        assert_eq!(content("Hallo\nWelt", Some("<p>Hallo<br>Welt</p>")), None);
        // HTML in Markdown wird nicht mitgesendet.
        assert!(!html_of("**a** <img src=x>").unwrap().contains("<img"));
    }

    #[test]
    fn erwaehnungen() {
        let id = |s: &str| OwnedUserId::try_from(s).unwrap();
        let (ben, benno) = (id("@ben:example.org"), id("@benno:example.org"));
        let names = [
            ("@Ben".to_owned(), Some(ben.clone())),
            ("@Ben Schulz".to_owned(), Some(benno.clone())),
            ("@ben:example.org".to_owned(), Some(ben.clone())),
            ("@room".to_owned(), None),
        ];
        let m = |s: &str| markdown(s, &names).unwrap();

        // Der längste Name gewinnt; die Adresse steht nur im Link.
        let o = m("Hallo @Ben Schulz, *siehe* @Ben!");
        assert_eq!(o.users, [benno.clone(), ben.clone()]);
        let j = json(&o.html.unwrap());
        assert!(
            j.contains(r#"{"t":"mention","c":["@Ben Schulz"],"id":"@benno:example.org"}"#),
            "{j}"
        );
        assert!(!j.contains("href"), "{j}");
        assert_eq!(m("@ben:example.org").users, [ben]);

        // Alle im Raum: ohne Link.
        let o = m("@room Achtung");
        assert!(o.room && o.users.is_empty() && o.html.is_none());

        // Kein Name, Teil einer E-Mail-Adresse, Code oder Link.
        for s in [
            "@Bender",
            "x@Ben",
            "`@Ben`",
            "```\n@Ben @room\n```",
            "[@Ben](https://example.org)",
        ] {
            let o = m(s);
            assert!(o.users.is_empty() && !o.room, "{s}");
        }
        // Nur Personen, keine Räume; ein leerer Name zeigt die Adresse.
        assert_eq!(
            json(r#"<a href="https://matrix.to/#/@x:example.org"></a>"#),
            r#"[{"t":"mention","c":["@x:example.org"],"id":"@x:example.org"}]"#
        );
        assert!(json(r#"<a href="https://matrix.to/#/!r:example.org">r</a>"#).contains("href"));
    }

    #[test]
    fn fremdes_html_verliert_alles_unbekannte() {
        assert_eq!(
            json(
                r#"<mx-reply>Zitat</mx-reply><b onclick="x()">a</b><script>x()</script><style>p{}</style><font color="red">b</font><img src="https://example.org/x" alt="Bild"><iframe src="https://example.org"></iframe>"#
            ),
            r#"[{"t":"strong","c":["a"]},"bBild"]"#
        );
        assert_eq!(json("<b>a\u{202e}b</b>"), r#"[{"t":"strong","c":["ab"]}]"#);
        assert_eq!(
            json("<pre><code class=\"x language-a&quot;b\">a<br>b</code></pre>"),
            r#"[{"t":"pre","code":"a\nb","lang":"ab"}]"#
        );
    }

    #[test]
    fn nur_web_adressen_werden_links() {
        let n = read(r#"<a href="https://example.org/ä">x</a><a href="javascript:x()">y</a><a href="https://a:b@example.org">z</a><a href="file:///etc">w</a>"#, true).unwrap();
        assert_eq!(link(&n, 1), Some("https://example.org/%C3%A4"));
        assert_eq!(link(&n, 2), None);
        let n = content(
            "Siehe (https://exämple.org/a), http://b.example.org. <x>",
            None,
        )
        .unwrap();
        assert_eq!(link(&n, 1), Some("https://xn--exmple-cua.org/a"));
        assert_eq!(link(&n, 2), Some("http://b.example.org/"));
        let j = serde_json::to_string(&n).unwrap();
        assert!(
            j.starts_with(r#"["Siehe (",{"t":"a","c":["https://exämple.org/a"]"#),
            "{j}"
        );
        assert!(j.ends_with(r#"". <x>"]"#), "{j}");
        // In Code bleibt eine Adresse Text.
        assert!(!json("<code>https://example.org</code>").contains("href"));
    }

    #[test]
    fn zu_tief_oder_zu_gross_ergibt_einfachen_text() {
        for tag in ["<b>", "<div>", "<blockquote>", "<ul><li>"] {
            assert_eq!(read(&tag.repeat(65_000 / tag.len()), true), None, "{tag}");
            assert_eq!(read(&tag.repeat(MAX_DEPTH + 1), true), None, "{tag}");
        }
        assert_eq!(read(&"<br>".repeat(16_000), true), None);
        assert_eq!(content("a", Some(&"<b>".repeat(20_000))), None);
    }

    #[test]
    fn stapel_reicht_fuer_die_tiefste_nachricht() {
        use matrix_sdk::ruma::html::{HtmlSanitizerMode, RemoveReplyFallback, sanitize_html};
        let run = || {
            for tag in ["<b>", "<a>", "<div>"] {
                let html = tag.repeat(65_536 / tag.len());
                sanitize_html(&html, HtmlSanitizerMode::Compat, RemoveReplyFallback::Yes);
            }
        };
        let t = std::thread::Builder::new().stack_size(STACK).spawn(run);
        t.unwrap().join().unwrap();
    }

    /// Zufällig gemischte Bruchstücke: nie ein Absturz, nie eine andere
    /// Adresse als `http` und `https`, Grenzen eingehalten.
    #[test]
    fn beliebige_eingaben_bleiben_in_den_grenzen() {
        const PARTS: &[&str] = &[
            "<b>",
            "</b>",
            "<p>",
            "</p>",
            "<pre>",
            "<code class='language-x'>",
            "</code>",
            "</pre>",
            "<a href='https://example.org/x'>",
            "<a href='javascript:x'>",
            "</a>",
            "<ul>",
            "<li>",
            "</ul>",
            "<table>",
            "<tr>",
            "<td>",
            "</table>",
            "<ol start='-1'>",
            "<br",
            "&#x202e;",
            "&lt;",
            "<!--",
            "-->",
            "https://",
            "https://ä.example/(a)",
            "http://a:b@c",
            ")",
            "**",
            "`",
            "```\n",
            "> ",
            "- ",
            "|a|b|\n|-|-|\n",
            "\n",
            " ",
            "\u{0}",
            "👩\u{200d}💻",
            "ä",
            "[x](https://example.org)",
            "<script>",
            "</",
        ];
        fn check(nodes: &[Node], depth: usize) {
            assert!(depth <= MAX_DEPTH + 1);
            for n in nodes {
                if let Node::Element(e) = n {
                    let h = e.href.as_deref().unwrap_or("https://");
                    assert!(h.starts_with("https://") || h.starts_with("http://"), "{h}");
                    check(&e.c, depth + 1);
                }
            }
        }
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        for _ in 0..4_000 {
            let mut s = String::new();
            for _ in 0..seed % 40 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                s.push_str(PARTS[(seed % PARTS.len() as u64) as usize]);
            }
            seed = seed.wrapping_add(1);
            check(&content(&s, Some(&s)).unwrap_or_default(), 0);
            if let Some(html) = html_of(&s) {
                check(&content(&s, Some(&html)).unwrap_or_default(), 0);
            }
        }
    }
}
