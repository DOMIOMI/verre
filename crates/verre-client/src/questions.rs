//! Answering the agent's questions, ported from `questionForm.ts`.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use verre_proto::Question;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub selected: Vec<String>,
    pub free_text: String,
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
        return Some(vec![text.to_owned()]);
    }
    answer.selected.first().map(|s| vec![s.clone()])
}

pub fn satisfied(question: &Question, answer: &Answer) -> bool {
    !question.required || resolve(question, answer).is_some()
}

/// Every answer, or `None` while a required one is missing. Empty optional ones are left out.
pub fn answers(
    questions: &[Question],
    drafts: &HashMap<String, Answer>,
) -> Option<BTreeMap<String, Vec<String>>> {
    let empty = Answer::default();
    let mut result = BTreeMap::new();
    for question in questions {
        match resolve(question, drafts.get(&question.id).unwrap_or(&empty)) {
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
        }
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
