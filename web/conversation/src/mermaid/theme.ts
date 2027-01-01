import type { Look } from "../proto.ts";
import type { Inks } from "./engrave.ts";
import { type MermaidSurface, themeSignatureOf } from "./signature.ts";

export { type MermaidSurface, themeSignatureOf };

const SERIES = {
  dark: ["#338ced", "#e76624", "#00a888", "#d28e05", "#e24d8b", "#0aac23", "#9887ef", "#eb6263"],
  light: ["#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac", "#008a17", "#6a4ce2", "#ec4647"],
} as const;

const FONT_FAMILY = "Shantell Sans, system-ui, -apple-system, BlinkMacSystemFont, \"Segoe UI\", sans-serif";

const C4_KINDS = ["Person", "System", "Container", "Component"].flatMap((kind) => [kind, `External${kind}`]);

function pick(look: Look, key: string, fallback: string): string {
  return look.colours[key] || fallback;
}

export function themeVariablesOf(look: Look, surface: MermaidSurface = "deep"): Record<string, string | boolean | Record<string, string>> {
  const series = look.isDark ? SERIES.dark : SERIES.light;
  const ink = pick(look, "ink", look.isDark ? "#191a1d" : "#ffffff");
  const text = pick(look, "text", look.isDark ? "#f1efeb" : "#1b1c1e");
  const deep = pick(look, "deep", ink);
  const panel = pick(look, "panel", deep);
  const raise = pick(look, "raise", panel);
  const raise2 = pick(look, "raise_2", raise);
  const ground = pick(look, surface, deep);
  const line = pick(look, "line", raise2);
  const branch = pick(look, "branch", line);
  const quiet = pick(look, "quiet", text);
  const faint = pick(look, "faint", quiet);
  const news = pick(look, "news", series[0]);
  const merged = pick(look, "merged", series[6]);
  const open = pick(look, "open", series[5]);
  const needsYou = pick(look, "needs_you", series[3]);
  const failed = pick(look, "failed", series[7]);

  return {
    darkMode: look.isDark,
    background: "transparent",
    fontFamily: FONT_FAMILY,
    fontSize: "14px",
    primaryColor: raise,
    primaryTextColor: text,
    primaryBorderColor: branch,
    secondaryColor: raise2,
    secondaryTextColor: text,
    secondaryBorderColor: line,
    tertiaryColor: panel,
    tertiaryTextColor: text,
    tertiaryBorderColor: line,
    mainBkg: raise,
    secondBkg: raise2,
    nodeBorder: branch,
    nodeTextColor: text,
    clusterBkg: panel,
    clusterBorder: line,
    defaultLinkColor: faint,
    lineColor: faint,
    textColor: text,
    titleColor: text,
    edgeLabelBackground: ground,
    noteBkgColor: raise2,
    noteTextColor: text,
    noteBorderColor: branch,
    actorBkg: raise,
    actorBorder: branch,
    actorTextColor: text,
    actorLineColor: line,
    signalColor: text,
    signalTextColor: text,
    labelBoxBkgColor: panel,
    labelBoxBorderColor: line,
    labelTextColor: text,
    loopTextColor: quiet,
    activationBkgColor: raise2,
    activationBorderColor: news,
    sequenceNumberColor: ink,
    sectionBkgColor: panel,
    altSectionBkgColor: raise,
    sectionBkgColor2: raise2,
    taskBkgColor: news,
    taskBorderColor: branch,
    taskTextColor: ink,
    taskTextOutsideColor: text,
    activeTaskBkgColor: merged,
    activeTaskBorderColor: merged,
    doneTaskBkgColor: open,
    doneTaskBorderColor: open,
    critBkgColor: failed,
    critBorderColor: failed,
    gridColor: line,
    todayLineColor: needsYou,
    labelColor: text,
    errorBkgColor: raise2,
    errorTextColor: failed,
    git0: series[0],
    git1: series[1],
    git2: series[2],
    git3: series[3],
    git4: series[4],
    git5: series[5],
    git6: series[6],
    git7: series[7],
    gitBranchLabel0: text,
    gitBranchLabel1: text,
    gitBranchLabel2: text,
    gitBranchLabel3: text,
    gitBranchLabel4: text,
    gitBranchLabel5: text,
    gitBranchLabel6: text,
    gitBranchLabel7: text,
    pie1: series[0],
    pie2: series[1],
    pie3: series[2],
    pie4: series[3],
    pie5: series[4],
    pie6: series[5],
    pie7: series[6],
    pie8: series[7],
    pieTitleTextColor: text,
    pieSectionTextColor: ink,
    pieLegendTextColor: text,
    pieStrokeColor: ground,
    cScale0: raise,
    cScale1: raise2,
    cScale2: panel,
    cScale3: series[0],
    cScale4: series[2],
    cScale5: series[6],
    cScale6: series[3],
    cScale7: series[1],
    xyChart: { plotColorPalette: series.join(",") },
    packet: { startByteColor: quiet, endByteColor: quiet, labelColor: text, titleColor: text, blockStrokeColor: branch, blockFillColor: raise },
    c4ElementTextColor: text,
    c4BoundaryColor: quiet,
    ...Object.fromEntries(C4_KINDS.flatMap((kind) => [[`c4${kind}BgColor`, raise], [`c4${kind}BorderColor`, branch]])),
  };
}

export function inksOf(look: Look, surface: MermaidSurface = "deep"): Inks {
  const variables = themeVariablesOf(look, surface);
  const colour = (name: string) => String(variables[name]).toLowerCase();
  return {
    ground: colour("edgeLabelBackground"),
    ink: colour("textColor"),
    quiet: colour("loopTextColor"),
    line: colour("lineColor"),
    series: look.isDark ? SERIES.dark : SERIES.light,
    theme: new Set(Object.values(variables).map((value) => String(value).toLowerCase())),
  };
}
