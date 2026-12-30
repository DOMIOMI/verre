//! Answering the agent's questions, ported from `questionForm.ts`.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use verre_proto::{AnswerFormat, Question};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub selected: Vec<String>,
    pub free_text: String,
}

/// The answer a question starts with, which is what the agent suggests.
pub fn suggested(question: &Question) -> Option<Answer> {
    let (selected, typed): (Vec<_>, Vec<_>) = question
        .suggested
        .iter()
        .cloned()
        .partition(|answer| question.choices.iter().any(|c| c.label == *answer));
    let free_text = typed
        .into_iter()
        .next()
        .filter(|_| question.allow_free_text)
        .unwrap_or_default();
    (!selected.is_empty() || !free_text.is_empty()).then_some(Answer {
        selected,
        free_text,
    })
}

/// The number as the agent reads it. A decimal comma is taken, but not where it could just as
/// well separate thousands.
fn number(text: &str, format: AnswerFormat) -> Option<String> {
    let text = text.strip_prefix('+').unwrap_or(text);
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    if format == AnswerFormat::Integer {
        return (digits(unsigned) && unsigned.len() <= 18).then(|| text.to_owned());
    }
    let text = match unsigned.split_once(',') {
        Some((whole, part)) => {
            if !digits(whole) || !digits(part) || (part.len() == 3 && whole != "0") {
                return None;
            }
            text.replace(',', ".")
        }
        None => text.to_owned(),
    };
    let plain = text
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E'));
    let value = text.parse::<f64>().ok().filter(|_| plain)?;
    value.is_finite().then_some(text)
}

/// What is wrong with the text typed, as a translation key.
pub fn problem(question: &Question, answer: &Answer) -> Option<&'static str> {
    let format = question.format.filter(|_| question.allow_free_text)?;
    let text = answer.free_text.trim();
    if text.is_empty() || number(text, format).is_some() {
        return None;
    }
    Some(match format {
        AnswerFormat::Integer => "request.needsInteger",
        AnswerFormat::Number => "request.needsNumber",
    })
}

/// A choice clicked: toggled for multiple choice, replacing otherwise.
pub fn select(question: &Question, answer: &Answer, label: &str) -> Answer {
    if question.multi_select {
        let mut selected = answer.selected.clone();
        match selected.iter().position(|s| s == label) {
            Some(at) => {
                selected.remove(at);
            }
            None => selected.push(label.to_owned()),
        }
        return Answer {
            selected,
            free_text: answer.free_text.clone(),
        };
    }
    if !question.required
        && answer.free_text.trim().is_empty()
        && answer.selected.first().map(String::as_str) == Some(label)
    {
        return Answer::default();
    }
    Answer {
        selected: vec![label.to_owned()],
        free_text: String::new(),
    }
}

pub fn type_text(question: &Question, answer: &Answer, text: &str) -> Answer {
    if !question.allow_free_text {
        return answer.clone();
    }
    let selected = if question.multi_select || text.trim().is_empty() {
        answer.selected.clone()
    } else {
        Vec::new()
    };
    Answer {
        selected,
        free_text: text.to_owned(),
    }
}

/// `None` while a required question has no answer.
pub fn resolve(question: &Question, answer: &Answer) -> Option<Vec<String>> {
    let text = if question.allow_free_text {
        answer.free_text.trim()
    } else {
        ""
    };
    if question.multi_select {
        let mut combined = answer.selected.clone();
        if !text.is_empty() && !combined.iter().any(|s| s == text) {
            combined.push(text.to_owned());
        }
        return if !combined.is_empty() {
            Some(combined)
        } else {
            (!question.required).then(Vec::new)
        };
    }
    if !text.is_empty() {
        return match question.format {
            Some(format) => number(text, format).map(|text| vec![text]),
            None => Some(vec![text.to_owned()]),
        };
    }
    answer.selected.first().map(|s| vec![s.clone()])
}

pub fn satisfied(question: &Question, answer: &Answer) -> bool {
    problem(question, answer).is_none()
        && (!question.required || resolve(question, answer).is_some())
}

/// Every answer, or `None` while a required one is missing. Empty optional ones are left out.
pub fn answers(
    questions: &[Question],
    drafts: &HashMap<String, Answer>,
) -> Option<BTreeMap<String, Vec<String>>> {
    let empty = Answer::default();
    let mut result = BTreeMap::new();
    for question in questions {
        let answer = drafts.get(&question.id).unwrap_or(&empty);
        if problem(question, answer).is_some() {
            return None;
        }
        match resolve(question, answer) {
            Some(answer) if !answer.is_empty() => {
                result.insert(question.id.clone(), answer);
            }
            Some(_) => {}
            None if question.required => return None,
            None => {}
        }
    }
    Some(result)
}

/// The key of Yes or No for a question whose only answers are `true` and `false`, which are still
/// what is sent.
pub fn yes_no(question: &Question, label: &str) -> Option<&'static str> {
    let choices = &question.choices;
    if choices.len() != 2
        || !choices
            .iter()
            .all(|c| c.label == "true" || c.label == "false")
    {
        return None;
    }
    Some(if label == "true" {
        "request.yes"
    } else {
        "request.no"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(multi: bool, free: bool, required: bool) -> Question {
        Question {
            id: "q".into(),
            header: None,
            text: "?".into(),
            choices: Vec::new(),
            multi_select: multi,
            allow_free_text: free,
            required,
            format: None,
            suggested: Vec::new(),
        }
    }

    #[test]
    fn numbers_are_checked_as_they_are_typed() {
        let read = |text, format| number(text, format);
        for (text, expected) in [
            ("3", Some("3")),
            ("+3", Some("3")),
            ("-12", Some("-12")),
            ("zwei", None),
            ("1.5", None),
            ("1,000", None),
        ] {
            assert_eq!(read(text, AnswerFormat::Integer).as_deref(), expected);
        }
        for (text, expected) in [
            ("0,5", Some("0.5")),
            ("-1.25", Some("-1.25")),
            ("0,125", Some("0.125")),
            ("1,000", None),
            ("1,2,3", None),
            ("1e3", Some("1e3")),
            ("inf", None),
            ("", None),
        ] {
            assert_eq!(read(text, AnswerFormat::Number).as_deref(), expected);
        }
        let mut asked = question(false, true, false);
        asked.format = Some(AnswerFormat::Integer);
        asked.suggested = vec!["3".into()];
        let answer = suggested(&asked).unwrap();
        assert_eq!(resolve(&asked, &answer), Some(vec!["3".into()]));
        let typed = type_text(&asked, &answer, "zwei");
        assert_eq!(problem(&asked, &typed), Some("request.needsInteger"));
        assert!(!satisfied(&asked, &typed));
        assert!(answers(&[asked], &HashMap::from([("q".into(), typed)])).is_none());
    }

    #[test]
    fn follows_the_web_answer_rules() {
        let single = question(false, true, false);
        let picked = select(&single, &Answer::default(), "a");
        assert_eq!(resolve(&single, &picked), Some(vec!["a".into()]));
        assert_eq!(select(&single, &picked, "a"), Answer::default());
        let typed = type_text(&single, &picked, "mine");
        assert!(typed.selected.is_empty());
        assert_eq!(resolve(&single, &typed), Some(vec!["mine".into()]));
        assert_eq!(
            resolve(&single, &type_text(&single, &picked, "  ")),
            Some(vec!["a".into()])
        );
        let multi = question(true, true, true);
        let mut answer = select(&multi, &Answer::default(), "a");
        answer = select(&multi, &answer, "b");
        answer = type_text(&multi, &answer, "a");
        assert_eq!(resolve(&multi, &answer), Some(vec!["a".into(), "b".into()]));
        assert!(!satisfied(&multi, &Answer::default()));
        assert!(answers(&[multi], &HashMap::new()).is_none());
        assert_eq!(
            type_text(&question(false, false, true), &picked, "x"),
            picked
        );
    }
}
