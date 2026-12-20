//! The Gemini route combines two independently configured providers. Keep menu
//! rows stable until a selection has been handled, even as model discovery finishes.
use pixo_ai::{
    keys::{self, Connection, Provider},
    models,
    openrouter::DEFAULT_MODEL,
};
use pixo_core::loc::t;

#[derive(Default)]
pub(crate) struct Catalog {
    revision: u64,
    pub google: bool,
    pub groq: bool,
    pub choices: Vec<(String, String)>,
}

impl Catalog {
    pub fn sync(&mut self) {
        let generation = keys::revision();
        if generation != self.revision {
            self.revision = generation;
            let usable =
                |p: Provider| matches!(p.status(), Connection::Saved | Connection::Verified);
            self.google = usable(Provider::Gemini);
            self.groq = usable(Provider::Groq);
            self.choices.clear();
        }
    }

    pub fn title<'a>(&self, model: &'a str, paired: bool) -> std::borrow::Cow<'a, str> {
        if model.is_empty() || model == DEFAULT_MODEL {
            return match (paired, self.google, self.groq) {
                (false, _, _) => "OpenRouter · Auto",
                (true, true, true) => "Gemini + Groq",
                (true, true, false) => "Gemini · Auto",
                (true, false, true) => "Groq · Auto",
                _ => "Connect AI",
            }
            .into();
        }
        if paired && model.starts_with("groq:") {
            return if self.groq {
                pixo_ai::groq::name(model).into()
            } else {
                "Check Groq key".into()
            };
        }
        if paired && !self.google {
            return "Check Gemini key".into();
        }
        model.rsplit('/').next().unwrap_or(model).into()
    }

    pub fn populate(&mut self, model: &str, paired: bool) {
        self.choices = vec![(DEFAULT_MODEL.to_owned(), t("Automatic"))];
        if paired && self.groq {
            self.add_groq(models::groq_now());
        }
        if paired && self.google {
            self.choices
                .extend(models::gemini_now().into_iter().map(|m| (m.id, m.name)));
        }
        if !model.is_empty()
            && !self.choices.iter().any(|m| m.0 == model)
            && (!paired
                || if model.starts_with("groq:") {
                    self.groq
                } else {
                    self.google
                })
        {
            self.choices
                .push((model.to_owned(), self.title(model, paired).into_owned()));
        }
    }

    fn add_groq(&mut self, list: Vec<models::GroqModel>) {
        self.choices.extend(
            list.into_iter()
                .map(|m| (format!("groq:{}", m.id), format!("Groq · {}", m.name))),
        );
    }
}

#[test]
fn groq_selection_keeps_the_router_prefix_and_full_model_path() {
    let mut c = Catalog {
        groq: true,
        ..Default::default()
    };
    assert_eq!(c.title(DEFAULT_MODEL, true), "Groq · Auto");
    c.google = true;
    assert_eq!(c.title(DEFAULT_MODEL, true), "Gemini + Groq");
    assert_eq!(c.title(DEFAULT_MODEL, false), "OpenRouter · Auto");
    c.add_groq(vec![models::GroqModel {
        id: "openai/gpt-oss-120b".into(),
        name: "GPT-OSS 120B".into(),
        rank: 1,
    }]);
    assert_eq!(c.choices[0].0, "groq:openai/gpt-oss-120b");
    assert_eq!(c.choices[0].1, "Groq · GPT-OSS 120B");
    assert_eq!(c.title(&c.choices[0].0, true), "Groq · GPT-OSS 120B");
}
