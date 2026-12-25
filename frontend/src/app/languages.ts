/** Languages to choose for a session. Any other tag works from the command line and the API. */
export const LANGUAGES: [string, string][] = [
  ['ar', 'Arabic'], ['zh-CN', 'Chinese (Simplified)'], ['zh-TW', 'Chinese (Traditional)'], ['cs', 'Czech'], ['da', 'Danish'], ['nl', 'Dutch'], ['fi', 'Finnish'], ['fr', 'French'],
  ['de', 'German'], ['el', 'Greek'], ['he', 'Hebrew'], ['hi', 'Hindi'], ['hu', 'Hungarian'], ['id', 'Indonesian'], ['it', 'Italian'], ['ja', 'Japanese'], ['ko', 'Korean'], ['nb', 'Norwegian'],
  ['pl', 'Polish'], ['pt-BR', 'Portuguese (Brazil)'], ['pt-PT', 'Portuguese (Portugal)'], ['ro', 'Romanian'], ['es', 'Spanish'], ['sv', 'Swedish'], ['th', 'Thai'], ['tr', 'Turkish'], ['uk', 'Ukrainian'], ['vi', 'Vietnamese'],
];
export function languageName(tag: string): string {
  if (tag === 'location') return 'The language of the place';
  if (tag === 'en-US' || tag === 'en') return 'English';
  try { return new Intl.DisplayNames('en', { type: 'language' }).of(tag) ?? tag; } catch { return tag; }
}
