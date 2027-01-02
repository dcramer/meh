export class ReportableError extends Error {}

export function logFailure(event: string, error: unknown, details: Record<string, string> = {}): void {
  const { name, code, stack } = (error ?? {}) as { name?: unknown; code?: unknown; stack?: unknown };
  const where = typeof stack === "string" ? stack.split("\n").filter((line) => /^\s+at /.test(line)).slice(0, 5).map((line) => line.trim()) : [];
  const message = error instanceof ReportableError ? error.message : undefined;
  console.error(JSON.stringify({ event, ...details, error: String(name), message, code: code === undefined ? undefined : String(code), where }));
}
