//! Accept one complete <img> tag. The tokenizer handles case, quoting and
//! entities. Any extra text, unsupported attribute or parse error stays source.
use super::{ImageEmbed, ImageSyntax, dimension};
use html5ever::tokenizer::{BufferQueue, StartTag, Token, TokenSink, TokenSinkResult, Tokenizer};
use std::cell::RefCell;

#[derive(Default)]
struct ImageTag(RefCell<Vec<Token>>);

impl TokenSink for ImageTag {
    type Handle = ();

    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        if !matches!(token, Token::EOFToken) {
            self.0.borrow_mut().push(token);
        }
        TokenSinkResult::Continue
    }
}

pub(super) fn parse(source: &str) -> Option<ImageEmbed> {
    let input = BufferQueue::default();
    input.push_back(source.into());
    let tokenizer = Tokenizer::new(ImageTag::default(), Default::default());
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let tokens = tokenizer.sink.0.into_inner();
    let [Token::TagToken(tag)] = tokens.as_slice() else {
        return None;
    };
    if tag.kind != StartTag || &*tag.name != "img" {
        return None;
    }

    let (mut src, mut alt, mut title) = ("", "", "");
    let (mut width, mut height, mut responsive) = (None, None, false);
    for attr in &tag.attrs {
        let value = attr.value.as_ref();
        match &*attr.name.local {
            "src" => src = value.trim(),
            "alt" => alt = value,
            "title" => title = value,
            "width" => width = Some(dimension(value.trim())?),
            "height" => height = Some(dimension(value.trim())?),
            "style" if responsive_style(value) => responsive = true,
            _ => return None,
        }
    }
    if src.is_empty() || src.chars().any(char::is_control) {
        return None;
    }
    match (width, height, responsive) {
        (Some(_), Some(_), false) | (None, None, true) => Some(ImageEmbed {
            destination: src.into(),
            width,
            height,
            syntax: ImageSyntax::Html {
                alt: alt.into(),
                title: title.into(),
                centered: responsive,
            },
        }),
        _ => None,
    }
}

fn responsive_style(style: &str) -> bool {
    let mut expected = [
        ("max-width", "100%"),
        ("height", "auto"),
        ("display", "block"),
        ("margin", "0 auto"),
    ]
    .to_vec();
    let css = style.to_ascii_lowercase();
    for rule in css.split(';').map(str::trim).filter(|r| !r.is_empty()) {
        let Some((key, value)) = rule.split_once(':') else {
            return false;
        };
        let Some(index) = expected
            .iter()
            .position(|&pair| pair == (key.trim(), value.trim()))
        else {
            return false;
        };
        expected.swap_remove(index);
    }
    expected.is_empty()
}
