import type { Question } from "~/api/types";
import type { Translate } from "~/i18n";

export interface QuestionDraft {
  selected: string[];
  freeText: string;
}

export const EMPTY_QUESTION_DRAFT: QuestionDraft = { selected: [], freeText: "" };

export function isQuestionRequired(question: Question): boolean {
  return question.required !== false;
}

/** The answers a card starts with, which are those the agent suggests. */
export function suggestedAnswers(questions: readonly Question[]): Record<string, QuestionDraft> {
  const drafts: Record<string, QuestionDraft> = {};
  for (const question of questions) {
    const isChoice = (answer: string) => question.choices.some((choice) => choice.label === answer);
    const selected = question.suggested?.filter(isChoice) ?? [];
    const freeText = (question.allowFreeText && question.suggested?.find((answer) => !isChoice(answer))) || "";
    if (selected.length || freeText) drafts[question.id] = { selected, freeText };
  }
  return drafts;
}

/** The number as the agent reads it. A decimal comma is taken, but not where it could just as well
 * separate thousands. */
function readNumber(typed: string, format: NonNullable<Question["format"]>): string | null {
  const text = typed.replace(/^\+/, "");
  if (format === "integer") return /^-?\d{1,18}$/.test(text) ? text : null;
  const comma = /^-?(\d+),(\d+)$/.exec(text);
  if (comma) return comma[2]!.length === 3 && comma[1] !== "0" ? null : text.replace(",", ".");
  return /^-?(\d+\.?\d*|\.\d+)(e[+-]?\d+)?$/i.test(text) && Number.isFinite(Number(text)) ? text : null;
}

/** What is wrong with the text typed, as a translation key. */
export function questionProblem(question: Question, draft: QuestionDraft | undefined) {
  const text = question.allowFreeText ? (draft?.freeText.trim() ?? "") : "";
  if (!text || !question.format || readNumber(text, question.format) !== null) return null;
  return question.format === "integer" ? "request.needsInteger" : "request.needsNumber";
}

export function selectQuestionChoice(
  question: Question,
  draft: QuestionDraft | undefined,
  label: string,
): QuestionDraft {
  const current = draft ?? EMPTY_QUESTION_DRAFT;
  if (question.multiSelect) {
    const selected = current.selected.includes(label)
      ? current.selected.filter((entry) => entry !== label)
      : [...current.selected, label];
    return { selected, freeText: current.freeText };
  }
  if (!isQuestionRequired(question) && current.freeText.trim().length === 0 && current.selected[0] === label) {
    return EMPTY_QUESTION_DRAFT;
  }
  return { selected: [label], freeText: "" };
}

export function setQuestionFreeText(
  question: Question,
  draft: QuestionDraft | undefined,
  freeText: string,
): QuestionDraft {
  if (!question.allowFreeText) return draft ?? EMPTY_QUESTION_DRAFT;
  const current = draft ?? EMPTY_QUESTION_DRAFT;
  if (question.multiSelect) {
    return { selected: current.selected, freeText };
  }
  return {
    selected: freeText.trim().length > 0 ? [] : current.selected,
    freeText,
  };
}

export function resolveQuestionAnswer(
  question: Question,
  draft: QuestionDraft | undefined,
): string[] | null {
  const current = draft ?? EMPTY_QUESTION_DRAFT;
  const text = question.allowFreeText ? current.freeText.trim() : "";
  if (question.multiSelect) {
    const combined =
      text && !current.selected.includes(text) ? [...current.selected, text] : [...current.selected];
    if (combined.length > 0) return combined;
    return isQuestionRequired(question) ? null : [];
  }
  if (text) {
    const answer = question.format ? readNumber(text, question.format) : text;
    return answer === null ? null : [answer];
  }
  if (current.selected.length > 0) return [current.selected[0]!];
  return null;
}

export function isQuestionSatisfied(
  question: Question,
  draft: QuestionDraft | undefined,
): boolean {
  if (questionProblem(question, draft)) return false;
  return !isQuestionRequired(question) || resolveQuestionAnswer(question, draft) !== null;
}

export function buildQuestionAnswers(
  questions: readonly Question[],
  drafts: Record<string, QuestionDraft>,
): Record<string, string[]> | null {
  const result: Record<string, string[]> = {};
  for (const question of questions) {
    if (questionProblem(question, drafts[question.id])) return null;
    const answer = resolveQuestionAnswer(question, drafts[question.id]);
    if (answer === null) {
      if (isQuestionRequired(question)) return null;
      continue;
    }
    if (answer.length > 0) {
      result[question.id] = answer;
    }
  }
  return result;
}

/** Yes or No for a question whose only answers are `true` and `false`, which are still what is sent. */
export function yesNo(question: Pick<Question, "choices">, label: string, t: Translate): string | null {
  if (question.choices.length !== 2 || !question.choices.every((choice) => choice.label === "true" || choice.label === "false")) return null;
  return t(label === "true" ? "request.yes" : "request.no");
}
