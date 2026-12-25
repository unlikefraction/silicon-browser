import type {
  EvalCase,
  PatternResult,
  JudgeResult,
  EvalResult,
  Provider,
  ProviderOptions,
} from "./types.ts";
import { claudeProvider } from "./claude.ts";

function testPatterns(
  response: string,
  evalCase: EvalCase,
): { pass: boolean; results: PatternResult[] } {
  const results: PatternResult[] = [];
  let pass = true;

  for (const pattern of evalCase.expectedPatterns) {
    const regex = new RegExp(pattern, "is");
    const matched = regex.test(response);
    results.push({ pattern, matched, type: "expected" });
    if (!matched) pass = false;
  }

  if (evalCase.forbiddenPatterns) {
    for (const pattern of evalCase.forbiddenPatterns) {
      const regex = new RegExp(pattern, "is");
      const matched = regex.test(response);
      results.push({ pattern, matched, type: "forbidden" });
      if (matched) pass = false;
    }
  }

  return { pass, results };
}

const JUDGE_PROMPT_TEMPLATE = `You are an eval judge scoring an AI agent's response to a browser automation task.

The agent was given a task and a skill file that instructs it to use agent-browser CLI commands.
Score the response on a scale of 1-5 based on the rubric below.

Rubric:
{rubric}

Response to judge:
<response>
{response}
</response>

Reply with ONLY a JSON object (no markdown fences, no other text):
{{"score": <1-5>, "reasoning": "<one sentence>"}}`;

const JUDGE_MODEL = "anthropic/claude-opus-4.6";

async function runLLMJudge(
  response: string,
  rubric: string,
  options: ProviderOptions,
): Promise<JudgeResult> {
  const prompt = JUDGE_PROMPT_TEMPLATE.replace("{rubric}", rubric).replace(
    "{response}",
    response,
  );

  // Judge always uses Claude regardless of eval provider
  const result = await claudeProvider.callRaw(prompt, {
    model: JUDGE_MODEL,
    timeout: options.timeout ?? 30_000,
  });

  if (result.error) {
    return { score: 0, reasoning: `Judge error: ${result.error}` };
  }

  try {
    const cleaned = result.output.replace(/```json\n?|```\n?/g, "").trim();
    const parsed = JSON.parse(cleaned);
    return {
      score: Math.max(0, Math.min(5, Number(parsed.score) || 0)),
      reasoning: String(parsed.reasoning || ""),
    };
  } catch {
    return {
      score: 0,
      reasoning: `Failed to parse judge response: ${result.output.slice(0, 200)}`,
    };
  }
}

export async function evaluate(
  evalCase: EvalCase,
  provider: Provider,
  options: { model?: string; judge?: boolean; timeout?: number; retries?: number } = {},
): Promise<EvalResult> {
  const providerOptions: ProviderOptions = {
    model: options.model,
    timeout: options.timeout,
  };
  const maxAttempts = Math.max(1, (options.retries ?? 0) + 1);
  let attempts = 0;
  let totalDurationMs = 0;
  let finalResponse = "";
  let finalPass = false;
  let finalResults: PatternResult[] = [];
  let finalError: string | undefined;

  for (let attempt = 1; attempt <= maxAttempts; attempt++) {
    attempts = attempt;

    const response = await provider.call(
      evalCase.prompt,
      providerOptions,
      evalCase.context,
    );
    totalDurationMs += response.durationMs;

    if (response.error) {
      finalError = response.error;
      finalResponse = "";
      finalResults = [];
      finalPass = false;
      break;
    }

    finalResponse = response.output;
    const { pass, results } = testPatterns(response.output, evalCase);
    finalPass = pass;
    finalResults = results;

    if (pass) {
      break;
    }
  }

  if (finalError) {
    return {
      caseId: evalCase.id,
      caseName: evalCase.name,
      category: evalCase.category,
      pass: false,
      attempts,
      retriesUsed: attempts - 1,
      patternResults: [],
      response: "",
      durationMs: totalDurationMs,
      error: finalError,
    };
  }

  let judge: JudgeResult | undefined;
  if (options.judge && evalCase.rubric) {
    judge = await runLLMJudge(
      finalResponse,
      evalCase.rubric,
      providerOptions,
    );
  }

  return {
    caseId: evalCase.id,
    caseName: evalCase.name,
    category: evalCase.category,
    pass: finalPass,
    attempts,
    retriesUsed: attempts - 1,
    patternResults: finalResults,
    judge,
    response: finalResponse,
    durationMs: totalDurationMs,
  };
}
