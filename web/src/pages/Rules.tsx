// The rules: what gets backed up and which plan it goes to. Edits are
// staged in the browser, checked there by the rule engine (WebAssembly) and
// previewed against this computer's files by the daemon; nothing is written
// until the review is saved. Order changes with arrows and the position
// menu; nothing is dragged.

import { useEffect, useMemo, useRef, useState, type FormEvent } from "react";

import type {
  Checked,
  ConfigChange,
  ConfigText,
  EngineAnswer,
  NodeView,
  PlanId,
  PreviewView,
  RuleEdit,
  RuleRow,
  RuleSpec,
  State,
  Totals,
} from "../api.generated";
import {
  Button,
  Chip,
  Confirm,
  Dialog,
  Empty,
  ErrorNotice,
  Field,
  Icon,
  IconButton,
  Menu,
  Notice,
  PageHead,
  Skeleton,
  type Tone,
} from "../components/ui";
import { diffLines, hunks } from "../diff";
import { loadEngine, type Engine } from "../engine";
import { bytes, count, relative } from "../format";
import {
  build,
  describe,
  expression,
  kinds,
  spec as matcherSpec,
  type Built,
  type Condition,
  type Join,
} from "../matcher";
import { useAct, useConfig, useConfigHistory, useExplanation, usePreview, useStatus } from "../queries";
import { Link } from "../router";

// ---------------------------------------------------------------- helpers

function useEngine(): { engine: Engine | null; error: unknown } {
  const [state, setState] = useState<{ engine: Engine | null; error: unknown }>({
    engine: null,
    error: null,
  });
  useEffect(() => {
    let live = true;
    loadEngine().then(
      (engine) => live && setState({ engine, error: null }),
      (error: unknown) => live && setState({ engine: null, error }),
    );
    return () => {
      live = false;
    };
  }, []);
  return state;
}

function useDebounced<T>(value: T, ms: number): T {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setDebounced(value), ms);
    return () => clearTimeout(timer);
  }, [value, ms]);
  return debounced;
}

function check(engine: Engine, files: ConfigText[], home: string): Checked {
  const answer = engine({ call: "check", files, home });
  if (answer.answer === "checked") return answer;
  return {
    rules: [],
    plans: [],
    tests: [],
    problems: [{ message: failed(answer) }],
  };
}

function failed(answer: EngineAnswer): string {
  return answer.answer === "failed" ? answer.message : "the rule engine answered something odd";
}

function tilde(path: string, home: string): string {
  if (home && (path === home || path.startsWith(`${home}/`))) return `~${path.slice(home.length)}`;
  return path;
}

function ruleTitle(spec: RuleSpec): string {
  return spec.name ?? describe(spec.match);
}

function verb(spec: RuleSpec): { label: string; tone?: Tone } {
  if (spec.action === "include") return { label: "Include", tone: "ok" };
  if (spec.action === "exclude") return { label: "Exclude", tone: "bad" };
  return { label: "Routes only", tone: "info" };
}

function routing(spec: RuleSpec): string | null {
  const parts: string[] = [];
  if (spec.if_routed_to) parts.push(`Only from ${spec.if_routed_to}`);
  if (spec.to) parts.push(spec.to.length ? `→ ${spec.to.join(", ")}` : "→ no plan");
  if (spec.to_add?.length) parts.push(`+ ${spec.to_add.join(", ")}`);
  if (spec.to_remove?.length) parts.push(`− ${spec.to_remove.join(", ")}`);
  return parts.length ? parts.join("  ") : null;
}

const stateChip: Record<State, { label: string; tone?: Tone }> = {
  in: { label: "In", tone: "ok" },
  out: { label: "Out", tone: "bad" },
  partly: { label: "Partly", tone: "warn" },
  not_selected: { label: "Not selected" },
};

function add(a: Totals, b: Totals): Totals {
  return { files: a.files + b.files, bytes: a.bytes + b.bytes };
}

const NONE: Totals = { files: 0, bytes: 0 };

/** What each rule decides in the preview, by position: the files and
 * bytes of every subtree one rule decided throughout. */
function decidedByRule(preview: PreviewView | undefined): Map<number, Totals> {
  const out = new Map<number, Totals>();
  const visit = (node: NodeView) => {
    const rule = node.rule ?? null;
    if (rule) {
      out.set(rule.position, add(out.get(rule.position) ?? NONE, add(node.included, node.left_out)));
      return;
    }
    for (const child of node.children ?? []) visit(child);
  };
  for (const root of preview?.roots ?? []) visit(root);
  return out;
}

/** Up to `limit` paths in the preview that rule `position` decided. */
function decidedPaths(preview: PreviewView | undefined, position: number, limit: number) {
  const out: NodeView[] = [];
  const visit = (node: NodeView) => {
    if (out.length >= limit) return;
    if (node.rule?.position === position) {
      out.push(node);
      return;
    }
    for (const child of node.children ?? []) visit(child);
  };
  for (const root of preview?.roots ?? []) visit(root);
  return out;
}

/** Tests that fail with `now` and didn't with `before`. */
function newlyFailing(now: Checked | null, before: Checked | null) {
  if (!now) return [];
  return now.tests.filter(
    (test) =>
      !test.passed &&
      !before?.tests.some((was) => !was.passed && was.label === test.label && was.path === test.path),
  );
}

function blankRule(plans: PlanId[]): RuleSpec {
  return {
    name: null,
    match: "glob:~/",
    action: "include",
    to: plans[0] ? [plans[0]] : null,
    to_add: [],
    to_remove: [],
    enabled: true,
  };
}

function useNow(): number {
  return useStatus(null).data?.now ?? Math.floor(Date.now() / 1000);
}

// ---------------------------------------------------------------- the page

type Editing = { file: string; index: number; spec: RuleSpec; isNew: boolean };

const NOTHING_STAGED: ConfigText[] = [];

export function Rules() {
  const config = useConfig();
  const { engine, error: engineError } = useEngine();
  const [staged, setStaged] = useState<ConfigText[] | null>(null);
  const [editError, setEditError] = useState<string | null>(null);
  const [editing, setEditing] = useState<Editing | null>(null);
  const [removing, setRemoving] = useState<RuleRow | null>(null);
  const [reviewing, setReviewing] = useState(false);
  const [saved, setSaved] = useState<ConfigChange | null>(null);
  const [selected, setSelected] = useState<number | null>(() => {
    const match = /^#rule-(\d+)$/.exec(window.location.hash);
    return match ? Number(match[1]) : null;
  });
  const [plan, setPlan] = useState<PlanId | null>(null);

  const home = config.data?.home ?? "";
  const current: ConfigText[] = useMemo(
    () => config.data?.files.map(({ path, text }) => ({ path, text })) ?? [],
    [config.data],
  );
  const files = staged ?? current;
  const changed = useMemo(
    () =>
      (staged ?? []).filter(
        (file) => current.find((c) => c.path === file.path)?.text !== file.text,
      ),
    [staged, current],
  );
  const dirty = changed.length > 0;

  const checked = useMemo(
    () => (engine && config.data ? check(engine, files, home) : null),
    [engine, config.data, files, home],
  );
  const before = useMemo(
    () => (engine && config.data ? check(engine, current, home) : null),
    [engine, config.data, current, home],
  );

  useEffect(() => {
    if (checked && selected && window.location.hash === `#rule-${selected}`) {
      document.getElementById(`rule-${selected}`)?.scrollIntoView({block: "center"});
    }
  }, [checked, selected]);

  // The preview follows edits a moment after they stop.
  const previewFiles = useDebounced(dirty ? changed : NOTHING_STAGED, 400);
  const preview = usePreview(config.data ? previewFiles : null, plan);
  const stats = useMemo(() => decidedByRule(preview.data), [preview.data]);

  const apply = (file: string, edit: RuleEdit): boolean => {
    if (!engine) return false;
    const text = files.find((f) => f.path === file)?.text ?? "";
    const answer = engine({ call: "edit", text, edit });
    if (answer.answer !== "edited") {
      setEditError(failed(answer));
      return false;
    }
    setEditError(null);
    setSaved(null);
    const next = files.some((f) => f.path === file)
      ? files.map((f) => (f.path === file ? { ...f, text: answer.text } : f))
      : [...files, { path: file, text: answer.text }];
    setStaged(next);
    return true;
  };

  const lastIndex = (file: string) =>
    Math.max(-1, ...(checked?.rules ?? []).filter((r) => r.at.file === file).map((r) => r.index));

  const selectRule = (position: number) => {
    setSelected(position);
    document
      .querySelector(`[data-testid="rule-${position}"]`)
      ?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  };

  if (config.isPending || (!engine && !engineError)) {
    return (
      <>
        <PageHead title="Rules">What gets backed up, and which plan it goes to.</PageHead>
        <div className="rules-grid">
          <Skeleton lines={5} />
          <Skeleton lines={4} />
        </div>
      </>
    );
  }
  if (config.error || engineError) {
    return (
      <>
        <PageHead title="Rules">What gets backed up, and which plan it goes to.</PageHead>
        <ErrorNotice
          error={config.error ?? engineError}
          retry={() => (config.error ? void config.refetch() : window.location.reload())}
        />
      </>
    );
  }

  const rules = checked?.rules ?? [];
  const plans = checked?.plans.length ? checked.plans : (before?.plans ?? []);
  const problems = checked?.problems ?? [];
  const failing = newlyFailing(checked, before);
  const mainFile = current[0]?.path ?? "sietch.toml";

  return (
    <>
      <PageHead
        title="Rules"
        actions={
          <Button
            kind="primary"
            disabled={problems.length > 0}
            onClick={() =>
              setEditing({
                file: mainFile,
                index: lastIndex(mainFile) + 1,
                spec: blankRule(plans),
                isNew: true,
              })
            }
          >
            <Icon name="plus" /> Add rule
          </Button>
        }
      >
        What gets backed up, and which plan it goes to. Later rules win over earlier ones.
      </PageHead>

      {dirty && (
        <div className="unsaved" role="region" aria-label="Changes not saved">
          <Icon name="info" />
          <div className="item-main">
            <div className="item-title">Changes not saved yet</div>
            <div className="item-sub">
              {failing.length
                ? `${count(failing.length, "test")} would fail`
                : "The preview shows them; nothing changes until you save."}
            </div>
          </div>
          <div className="row">
            <Button onClick={() => setStaged(null)}>Discard</Button>
            <Button kind="primary" onClick={() => setReviewing(true)}>
              Review and save
            </Button>
          </div>
        </div>
      )}
      {saved && !dirty && (
        <Notice
          title={`Saved as change #${saved.id}`}
          action={<UndoButton change={saved} label="Undo" onDone={() => setSaved(null)} />}
        >
          {saved.summary}
        </Notice>
      )}
      {editError && (
        <Notice tone="bad" title="That edit couldn't be made">
          {editError}
        </Notice>
      )}
      {problems.length > 0 && (
        <Notice tone="bad" title="The config has problems">
          {problems.map((p) => (p.at ? `${p.at.file}:${p.at.line}: ${p.message}` : p.message)).join("\n")}
        </Notice>
      )}

      <div className="rules-grid">
        <div className="stack" style={{ gap: 16 }}>
          <section className="card" aria-labelledby="rules-title">
            <div className="card-head">
              <h2 id="rules-title">Rules</h2>
              <span className="muted small">{count(rules.length, "rule")}, in order</span>
            </div>
            {rules.length === 0 && problems.length === 0 ? (
              <Empty icon="rules" title="No rules yet">
                Rules pick what gets backed up and which plan it goes to. Nothing is backed up
                until a rule includes it.
                {plans.length === 0 && (
                  <>
                    {" "}
                    First <Link to="/setup">set up a plan</Link>.
                  </>
                )}
              </Empty>
            ) : (
              <ol className="list rules" aria-label="Rules in order">
                {rules.map((row) => (
                  <RuleItem
                    key={`${row.at.file}:${row.index}`}
                    row={row}
                    selected={selected === row.position}
                    lastIndex={lastIndex(row.at.file)}
                    stats={preview.data && !preview.isPlaceholderData ? stats.get(row.position) : undefined}
                    onEdit={() =>
                      setEditing({ file: row.at.file, index: row.index, spec: row.spec, isNew: false })
                    }
                    onChange={(edit) => apply(row.at.file, edit)}
                    onDuplicate={() =>
                      setEditing({
                        file: row.at.file,
                        index: row.index + 1,
                        spec: {
                          ...row.spec,
                          name: row.spec.name ? `${row.spec.name} (copy)` : null,
                        },
                        isNew: true,
                      })
                    }
                    onRemove={() => setRemoving(row)}
                  />
                ))}
              </ol>
            )}
          </section>
          <TestsCard checked={checked} failing={failing} />
        </div>

        <div className="stack" style={{ gap: 16 }}>
          <PreviewCard
            preview={preview}
            plans={plans}
            plan={plan}
            setPlan={setPlan}
            home={home}
            onRule={selectRule}
          />
          <ExplainCard staged={dirty ? changed : NOTHING_STAGED} home={home} onRule={selectRule} />
          <HistoryCard />
        </div>
      </div>

      <RuleDialog
        editing={editing}
        engine={engine}
        files={files}
        plans={plans}
        home={home}
        onClose={() => setEditing(null)}
        onApply={(edit) => {
          if (editing && apply(editing.file, edit)) setEditing(null);
        }}
      />
      <Confirm
        open={removing !== null}
        title={`Delete ${removing ? ruleTitle(removing.spec) : "rule"}?`}
        confirm="Delete rule"
        danger
        onCancel={() => setRemoving(null)}
        onConfirm={() => {
          if (removing) apply(removing.at.file, { edit: "remove", index: removing.index });
          setRemoving(null);
        }}
      >
        <p>It's taken out of the staged rules; nothing changes until you save.</p>
      </Confirm>
      <ReviewDialog
        open={reviewing}
        changed={changed}
        current={current}
        failing={failing}
        onClose={() => setReviewing(false)}
        onSaved={(change) => {
          setReviewing(false);
          setStaged(null);
          setSaved(change);
        }}
      />
    </>
  );
}

// ---------------------------------------------------------------- rule list

function RuleItem({
  row,
  selected,
  lastIndex,
  stats,
  onEdit,
  onChange,
  onDuplicate,
  onRemove,
}: {
  row: RuleRow;
  selected: boolean;
  /** The index of the last rule in this rule's file. */
  lastIndex: number;
  stats: Totals | undefined;
  onEdit: () => void;
  onChange: (edit: RuleEdit) => void;
  onDuplicate: () => void;
  onRemove: () => void;
}) {
  const { spec } = row;
  const title = ruleTitle(spec);
  const action = verb(spec);
  const route = routing(spec);
  const move = (to: number) => onChange({ edit: "move", from: row.index, to });
  const first = row.index === 0;
  const last = row.index === lastIndex;
  return (
    <li id={`rule-${row.position}`} data-testid={`rule-${row.position}`} data-selected={selected || undefined} data-off={!spec.enabled || undefined}>
      <Menu label={`Position of ${title}`} button={`#${row.position}`}>
        {(close) => (
          <>
            <button
              role="menuitem"
              type="button"
              disabled={first}
              onClick={() => {
                move(0);
                close();
              }}
            >
              Move to the top
            </button>
            <button
              role="menuitem"
              type="button"
              disabled={last}
              onClick={() => {
                move(lastIndex);
                close();
              }}
            >
              Move to the bottom
            </button>
            <div className="menu-label">
              Later rules win. Rules move within {row.at.file}.
            </div>
          </>
        )}
      </Menu>
      <div className="item-main">
        <div className="row" style={{ gap: 8 }}>
          <button type="button" className="link-button item-title" onClick={onEdit}>
            {title}
          </button>
          <Chip tone={action.tone}>{action.label}</Chip>
          {!spec.enabled && <Chip>Off</Chip>}
        </div>
        {spec.name && <div className="item-sub mono">{describe(spec.match)}</div>}
        <div className="item-sub">
          {[
            route,
            stats ? `decides ${count(stats.files, "file")}, ${bytes(stats.bytes)}` : null,
          ]
            .filter(Boolean)
            .join(" · ")}
        </div>
      </div>
      <div className="row" style={{ gap: 4 }}>
        <IconButton icon="up" label={`Move ${title} up`} disabled={first} onClick={() => move(row.index - 1)} />
        <IconButton icon="down" label={`Move ${title} down`} disabled={last} onClick={() => move(row.index + 1)} />
        <Menu label={`Actions for ${title}`} button={<Icon name="more" />}>
          {(close) => (
            <>
              <button
                role="menuitem"
                type="button"
                onClick={() => {
                  onEdit();
                  close();
                }}
              >
                Edit…
              </button>
              <button
                role="menuitem"
                type="button"
                onClick={() => {
                  onChange({ edit: "enable", index: row.index, enabled: !spec.enabled });
                  close();
                }}
              >
                {spec.enabled ? "Turn off" : "Turn on"}
              </button>
              <button
                role="menuitem"
                type="button"
                onClick={() => {
                  onDuplicate();
                  close();
                }}
              >
                Duplicate…
              </button>
              <button
                role="menuitem"
                type="button"
                onClick={() => {
                  onRemove();
                  close();
                }}
              >
                Delete…
              </button>
            </>
          )}
        </Menu>
      </div>
    </li>
  );
}

// ---------------------------------------------------------------- editor

type Draft = {
  name: string;
  action: "include" | "exclude" | "route";
  built: Built | null;
  to: PlanId[];
};

function draftOf(spec: RuleSpec): Draft {
  return {
    name: spec.name ?? "",
    action: spec.action ?? "route",
    built: build(spec.match),
    to: spec.to ?? [],
  };
}

function specOf(draft: Draft, original: RuleSpec): RuleSpec {
  const routes = draft.action !== "exclude";
  return {
    ...original,
    name: draft.name.trim() || null,
    match: draft.built ? matcherSpec(draft.built) : original.match,
    action: draft.action === "route" ? null : draft.action,
    to: routes ? draft.to : null,
    to_add: routes ? original.to_add : [],
    to_remove: routes ? original.to_remove : [],
    if_routed_to: routes ? original.if_routed_to : null,
  };
}

function RuleDialog({
  editing,
  engine,
  files,
  plans,
  home,
  onClose,
  onApply,
}: {
  editing: Editing | null;
  engine: Engine | null;
  files: ConfigText[];
  plans: PlanId[];
  home: string;
  onClose: () => void;
  onApply: (edit: RuleEdit) => void;
}) {
  const [draft, setDraft] = useState<Draft | null>(null);
  useEffect(() => setDraft(editing ? draftOf(editing.spec) : null), [editing]);

  // Kept by value, so the checks and the sample below only rerun when the
  // rule itself changes, not on every render.
  const ruleKey = editing && draft ? JSON.stringify(specOf(draft, editing.spec)) : null;
  const rule = useMemo(() => (ruleKey ? (JSON.parse(ruleKey) as RuleSpec) : null), [ruleKey]);
  const edit: RuleEdit | null = useMemo(
    () =>
      editing && rule
        ? editing.isNew
          ? { edit: "insert", index: editing.index, rule }
          : { edit: "replace", index: editing.index, rule }
        : null,
    [editing, rule],
  );

  const problems = useMemo(() => {
    if (!engine || !rule) return [];
    const empty = draft?.built?.conditions.some((c) => c.kind !== "gitignored" && !c.value.trim());
    if (empty) return ["Fill in every condition."];
    const answer = engine({ call: "validate", rule, plans, home });
    return answer.answer === "validated" ? answer.problems : [failed(answer)];
  }, [engine, rule, plans, home, draft?.built]);

  // The config with this rule in it, to preview what it would match.
  const candidate = useMemo(() => {
    if (!engine || !editing || !edit || problems.length) return null;
    const text = files.find((f) => f.path === editing.file)?.text ?? "";
    const answer = engine({ call: "edit", text, edit });
    if (answer.answer !== "edited") return null;
    const next = { path: editing.file, text: answer.text };
    const checked = check(engine, [...files.filter((f) => f.path !== editing.file), next], home);
    const position = checked.rules.find(
      (r) => r.at.file === editing.file && r.index === editing.index,
    )?.position;
    return position === undefined ? null : { files: [next], position };
  }, [engine, editing, edit, problems.length, files, home]);
  const sampleFiles = useDebounced(candidate?.files ?? null, 500);
  const sample = usePreview(sampleFiles, null);
  const matches =
    candidate && sampleFiles === candidate.files && !sample.isPlaceholderData
      ? decidedPaths(sample.data, candidate.position, 6)
      : null;

  if (!editing || !draft) return <Dialog open={false} title="Rule" onClose={onClose}>{null}</Dialog>;

  const set = (patch: Partial<Draft>) => setDraft({ ...draft, ...patch });
  const setConditions = (conditions: Condition[], join?: Join) =>
    set({ built: { join: join ?? draft.built?.join ?? "one", conditions } });
  const conditions = draft.built?.conditions ?? [];

  return (
    <Dialog
      open
      wide
      title={editing.isNew ? "New rule" : `Edit ${ruleTitle(editing.spec)}`}
      onClose={onClose}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            kind="primary"
            disabled={problems.length > 0 || !edit}
            onClick={() => edit && onApply(edit)}
          >
            {editing.isNew ? "Add rule" : "Apply"}
          </Button>
        </>
      }
    >
      <Field label="Name" hint="Shown in the list, in explanations and in the preview.">
        {(id) => (
          <input
            id={id}
            value={draft.name}
            placeholder="documents"
            onChange={(e) => set({ name: e.target.value })}
          />
        )}
      </Field>

      <fieldset className="choices" aria-label="What it does">
        <legend>What it does</legend>
        {(
          [
            ["include", "Include", "Back up what it matches."],
            ["exclude", "Exclude", "Leave out what it matches, even if an earlier rule took it."],
            ["route", "Only choose plans", "Change which plans what it matches goes to."],
          ] as const
        ).map(([value, label, help]) => (
          <label key={value} className="choice">
            <input
              type="radio"
              name="action"
              checked={draft.action === value}
              onChange={() => set({ action: value })}
            />
            <span>
              <strong>{label}</strong>
              <br />
              <span className="small muted">{help}</span>
            </span>
          </label>
        ))}
      </fieldset>

      <fieldset className="matcher" aria-label="What it matches">
        <legend>What it matches</legend>
        {draft.built === null ? (
          <p className="muted">
            <code>{describe(editing.spec.match)}</code> is nested too deep to edit here; it stays
            as it is. Change it in {editing.file}.
          </p>
        ) : (
          <>
            {conditions.length > 1 && (
              <select
                aria-label="Combine conditions"
                value={draft.built.join}
                onChange={(e) => setConditions(conditions, e.target.value as Join)}
              >
                <option value="all">All of these</option>
                <option value="any">Any of these</option>
              </select>
            )}
            {conditions.map((condition, idx) => (
              <ConditionRow
                key={idx}
                index={idx}
                condition={condition}
                removable={conditions.length > 1}
                onChange={(next) => setConditions(conditions.map((c, i) => (i === idx ? next : c)))}
                onRemove={() => {
                  const rest = conditions.filter((_, i) => i !== idx);
                  setConditions(rest, rest.length > 1 ? undefined : "one");
                }}
              />
            ))}
            <div>
              <Button
                size="small"
                onClick={() =>
                  setConditions(
                    [...conditions, { kind: "name", value: "", not: false }],
                    draft.built?.join === "one" ? "all" : undefined,
                  )
                }
              >
                <Icon name="plus" /> Add a condition
              </Button>
            </div>
          </>
        )}
        {problems.length > 0 && (
          <ul className="problems" role="alert">
            {problems.map((p) => (
              <li key={p}>{p}</li>
            ))}
          </ul>
        )}
      </fieldset>

      {draft.action !== "exclude" && (
        <fieldset className="plans" aria-label="Plans">
          <legend>Goes to</legend>
          {plans.length === 0 && <p className="muted">There are no plans yet.</p>}
          {plans.map((p) => (
            <label key={p} className="row" style={{ gap: 8 }}>
              <input
                type="checkbox"
                checked={draft.to.includes(p)}
                onChange={(e) =>
                  set({ to: e.target.checked ? [...draft.to, p] : draft.to.filter((x) => x !== p) })
                }
              />
              {p}
            </label>
          ))}
        </fieldset>
      )}

      <section aria-label="Matches here" className="sample">
        <h3>Matches here</h3>
        {problems.length > 0 ? (
          <p className="muted">Once the rule is valid, what it decides on this computer shows here.</p>
        ) : matches === null ? (
          <p className="muted">Looking…</p>
        ) : matches.length === 0 ? (
          <p className="muted">
            It decides nothing here: no path it matches, or later rules decide them.
          </p>
        ) : (
          <ul className="mono small">
            {matches.map((node) => (
              <li key={node.path}>
                {tilde(node.path, home)}
                {node.kind === "dir" ? "/" : ""} <span className="muted">
                  {stateChip[node.state].label.toLowerCase()}
                </span>
              </li>
            ))}
          </ul>
        )}
      </section>
    </Dialog>
  );
}

function ConditionRow({
  index,
  condition,
  removable,
  onChange,
  onRemove,
}: {
  index: number;
  condition: Condition;
  removable: boolean;
  onChange: (c: Condition) => void;
  onRemove: () => void;
}) {
  const kind = kinds.find((k) => k.kind === condition.kind) ?? kinds[0]!;
  const n = index + 1;
  return (
    <div className="condition">
      <select
        aria-label={`Condition ${n}`}
        value={condition.kind}
        onChange={(e) => onChange({ ...condition, kind: e.target.value as Condition["kind"] })}
      >
        {kinds.map((k) => (
          <option key={k.kind} value={k.kind}>
            {k.label}
          </option>
        ))}
      </select>
      {condition.kind !== "gitignored" && (
        <input
          aria-label={`Value ${n}`}
          className="mono"
          value={condition.value}
          placeholder={kind.placeholder}
          onChange={(e) => onChange({ ...condition, value: e.target.value })}
        />
      )}
      <label className="row small" style={{ gap: 6 }}>
        <input
          type="checkbox"
          checked={condition.not}
          onChange={(e) => onChange({ ...condition, not: e.target.checked })}
        />
        Not
      </label>
      {removable && (
        <IconButton icon="x" label={`Remove condition ${n}`} onClick={onRemove} />
      )}
      <span className="sr-only">{expression(condition)}</span>
    </div>
  );
}

// ---------------------------------------------------------------- preview

function PreviewCard({
  preview,
  plans,
  plan,
  setPlan,
  home,
  onRule,
}: {
  preview: ReturnType<typeof usePreview>;
  plans: PlanId[];
  plan: PlanId | null;
  setPlan: (plan: PlanId | null) => void;
  home: string;
  onRule: (position: number) => void;
}) {
  const data = preview.data;
  return (
    <section className="card" aria-labelledby="preview-title" aria-busy={preview.isFetching || undefined}>
      <div className="card-head">
        <h2 id="preview-title">Preview</h2>
        {preview.isFetching && data && <span className="muted small">Updating…</span>}
        <span className="spacer" />
        <select
          aria-label="Plan to preview"
          value={plan ?? ""}
          onChange={(e) => setPlan(e.target.value || null)}
        >
          <option value="">Every plan</option>
          {plans.map((p) => (
            <option key={p} value={p}>
              {p}
            </option>
          ))}
        </select>
      </div>
      <div className="card-body stack preview" style={{ gap: 12 }}>
        {preview.error ? (
          <ErrorNotice error={preview.error} retry={() => void preview.refetch()} />
        ) : !data ? (
          <div className="stack" style={{ gap: 10 }} aria-label="Loading">
            <div className="skeleton" style={{ width: "70%", height: 14 }} />
            <div className="skeleton" style={{ width: "55%", height: 14 }} />
            <div className="skeleton" style={{ width: "62%", height: 14 }} />
          </div>
        ) : data.roots.length === 0 ? (
          <p className="muted">
            No include rule starts from a folder yet, so there's nothing to walk.
          </p>
        ) : (
          <>
            <p className="small" data-testid="preview-totals">
              <strong>{plan ? `Goes to ${plan}:` : "Backed up:"}</strong>{" "}
              {count(data.included.files, "file")}, {bytes(data.included.bytes)}
              <span className="muted"> · left out: {count(data.left_out.files, "file")}</span>
              {data.errors > 0 && <span className="muted"> · {data.errors} unreadable</span>}
            </p>
            {!plan && data.plans.length > 1 && (
              <p className="small muted">
                {data.plans
                  .map((p) => `${p.plan}: ${count(p.files, "file")}, ${bytes(p.bytes)}`)
                  .join(" · ")}
              </p>
            )}
            <ul className="tree" role="tree" aria-label="What the rules pick">
              {data.roots.map((root) => (
                <TreeNode key={root.path} node={root} label={tilde(root.path, home)} depth={0} onRule={onRule} />
              ))}
            </ul>
          </>
        )}
      </div>
    </section>
  );
}

function TreeNode({
  node,
  label,
  depth,
  onRule,
}: {
  node: NodeView;
  label: string;
  depth: number;
  onRule: (position: number) => void;
}) {
  const children = node.children ?? [];
  const [open, setOpen] = useState(depth < 1);
  const state = stateChip[node.state];
  const totals = node.state === "in" || node.state === "partly" ? node.included : add(node.included, node.left_out);
  const dir = node.kind === "dir";
  return (
    <li role="treeitem" aria-expanded={children.length ? open : undefined} aria-label={label}>
      <div className="tree-row">
        {children.length ? (
          <button
            type="button"
            className="tree-toggle"
            aria-label={`${open ? "Close" : "Open"} ${label}`}
            onClick={() => setOpen(!open)}
          >
            <Icon name={open ? "down" : "right"} />
          </button>
        ) : (
          <span className="tree-toggle" />
        )}
        <Icon name={dir ? "folder" : "file"} />
        <span className="tree-main">
          <span className="tree-name mono">
            {label}
            {dir && !label.endsWith("/") ? "/" : ""}
          </span>
          <Chip tone={state.tone}>{state.label}</Chip>
          {node.rule && (
            <button type="button" className="link-button small" onClick={() => onRule(node.rule!.position)}>
              #{node.rule.position}
              {node.rule.name ? ` ${node.rule.name}` : ""}
            </button>
          )}
          {node.plans && node.plans.length > 0 && (
            <span className="small muted">→ {node.plans.join(", ")}</span>
          )}
        </span>
        <span className="small muted tree-size">
          {node.error
            ? "can't read"
            : node.not_walked
              ? "not looked into"
              : dir
                ? `${count(totals.files, "file")}, ${bytes(totals.bytes)}`
                : bytes(totals.bytes)}
        </span>
      </div>
      {open && children.length > 0 && (
        <ul role="group">
          {children.map((child) => (
            <TreeNode key={child.path} node={child} label={child.name} depth={depth + 1} onRule={onRule} />
          ))}
        </ul>
      )}
    </li>
  );
}

// ---------------------------------------------------------------- explain

function ExplainCard({
  staged,
  home,
  onRule,
}: {
  staged: ConfigText[];
  home: string;
  onRule: (position: number) => void;
}) {
  const [path, setPath] = useState("");
  const explanation = useExplanation(staged);
  const busy = explanation.isFetching;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (path.trim()) explanation.ask(path.trim());
  };
  const result = explanation.error ? { error: explanation.error } : null;
  const view = explanation.data;
  const verdict =
    view?.verdict === "included"
      ? { label: "Backed up", tone: "ok" as const }
      : view?.verdict === "excluded"
        ? { label: "Left out", tone: "bad" as const }
        : { label: "Not selected", tone: undefined };
  return (
    <section className="card" aria-labelledby="explain-title">
      <div className="card-head">
        <h2 id="explain-title">Explain a path</h2>
      </div>
      <div className="card-body stack" style={{ gap: 12 }}>
        <form className="row" onSubmit={(e) => void submit(e)} style={{ gap: 8 }}>
          <input
            aria-label="Path to explain"
            className="mono grow"
            placeholder="~/Documents/report.pdf"
            value={path}
            onChange={(e) => setPath(e.target.value)}
          />
          <Button type="submit" busy={busy}>
            Explain
          </Button>
        </form>
        {result?.error ? <ErrorNotice error={result.error} /> : null}
        {view && (
          <div className="stack" style={{ gap: 8 }} data-testid="explanation">
            <div className="row" style={{ gap: 8 }}>
              <span className="mono">{tilde(view.path, home)}</span>
              <Chip tone={verdict.tone}>{verdict.label}</Chip>
            </div>
            {!view.exists && (
              <p className="small muted">It isn't there now; it's explained as a file.</p>
            )}
            {view.matches.length === 0 ? (
              <p className="small muted">No rule matches it, so nothing selects it.</p>
            ) : (
              <ol className="small explain-matches">
                {view.matches.map((m) => (
                  <li key={`${m.rule.position}-${m.via ?? ""}`}>
                    <button type="button" className="link-button" onClick={() => onRule(m.rule.position)}>
                      #{m.rule.position}
                      {m.rule.name ? ` ${m.rule.name}` : ""}
                    </button>{" "}
                    {m.action ?? "routes"}
                    {m.via && <span className="muted"> (via {tilde(m.via, home)})</span>}
                    {view.decided_by?.position === m.rule.position && (
                      <>
                        {" "}
                        <Chip>decides</Chip>
                      </>
                    )}
                  </li>
                ))}
              </ol>
            )}
            {view.plans.length > 0 && (
              <p className="small">
                Goes to{" "}
                {view.plans.map((route) => `${route.plan} (by #${route.by.position})`).join(", ")}
              </p>
            )}
          </div>
        )}
      </div>
    </section>
  );
}

// ---------------------------------------------------------------- tests

function TestsCard({ checked, failing }: { checked: Checked | null; failing: Checked["tests"] }) {
  const tests = checked?.tests ?? [];
  const passed = tests.filter((t) => t.passed).length;
  return (
    <section className="card" aria-labelledby="tests-title">
      <div className="card-head">
        <h2 id="tests-title">Tests</h2>
        {tests.length > 0 && (
          <Chip tone={passed === tests.length ? "ok" : "bad"}>
            {passed} of {tests.length} pass
          </Chip>
        )}
      </div>
      {tests.length === 0 ? (
        <div className="card-body">
          <p className="muted small">
            No rule tests yet. A <code>[[test]]</code> in the config pins down what must stay in
            or out, and an edit that breaks one isn't saved.
          </p>
        </div>
      ) : (
        <ul className="list" aria-label="Rule tests">
          {tests.map((test) => (
            <li key={`${test.at.file}:${test.at.line}`} data-testid="test">
              <Icon name={test.passed ? "check" : "alert"} />
              <div className="item-main">
                <div className="row" style={{ gap: 8 }}>
                  <span className="mono">{test.path}</span>
                  <Chip tone={test.passed ? "ok" : "bad"}>
                    {test.passed ? "Passes" : failing.includes(test) ? "Would fail" : "Fails"}
                  </Chip>
                </div>
                <div className="item-sub">
                  {test.label} · {test.at.file}:{test.at.line}
                  {test.problems?.length ? ` · ${test.problems.join("; ")}` : ""}
                </div>
              </div>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

// ---------------------------------------------------------------- history

function UndoButton({
  change,
  label,
  onDone,
}: {
  change: ConfigChange;
  label: string;
  onDone?: () => void;
}) {
  const act = useAct();
  const [asking, setAsking] = useState(false);
  return (
    <>
      <Button size="small" onClick={() => setAsking(true)}>
        {label}
      </Button>
      <Confirm
        open={asking}
        title={`Go back to before #${change.id}?`}
        confirm="Go back"
        busy={act.isPending}
        onCancel={() => setAsking(false)}
        onConfirm={() =>
          act.mutate(
            { request: "config_revert", change: change.id },
            {
              onSuccess: () => {
                setAsking(false);
                onDone?.();
              },
            },
          )
        }
      >
        <p>
          The config goes back to how it was before “{change.summary}”. Changes made after it
          are undone too. Going back is itself a change, so it can be undone.
        </p>
        {act.error && <ErrorNotice error={act.error} />}
      </Confirm>
    </>
  );
}

function HistoryCard() {
  const history = useConfigHistory();
  const now = useNow();
  const [all, setAll] = useState(false);
  const changes = history.data?.changes ?? [];
  const shown = all ? changes : changes.slice(0, 5);
  return (
    <section className="card" aria-labelledby="history-title">
      <div className="card-head">
        <h2 id="history-title">History</h2>
      </div>
      {history.error ? (
        <div className="card-body">
          <ErrorNotice error={history.error} retry={() => void history.refetch()} />
        </div>
      ) : history.isPending ? (
        <div className="card-body">
          <div className="skeleton" style={{ width: "60%", height: 14 }} />
        </div>
      ) : changes.length === 0 ? (
        <div className="card-body">
          <p className="muted small">
            No changes yet. Every change sietch makes to the config is kept here, and can be
            undone.
          </p>
        </div>
      ) : (
        <>
          <ul className="list" aria-label="Config changes">
            {shown.map((change) => (
              <li key={change.id} data-testid={`change-${change.id}`}>
                <span className="muted small">#{change.id}</span>
                <div className="item-main">
                  <div>{change.summary}</div>
                  <div className="item-sub">
                    {relative(change.at, now)} · {change.files.join(", ")}
                  </div>
                </div>
                <UndoButton change={change} label="Go back" />
              </li>
            ))}
          </ul>
          {changes.length > shown.length && (
            <div className="card-body">
              <Button size="small" onClick={() => setAll(true)}>
                Show all {changes.length}
              </Button>
            </div>
          )}
        </>
      )}
    </section>
  );
}

// ---------------------------------------------------------------- review

function PlanChanges({ changed }: { changed: ConfigText[] }) {
  const before = usePreview([], null);
  const after = usePreview(changed, null);
  if (before.error || after.error) {
    return <ErrorNotice error={before.error ?? after.error} />;
  }
  if (!before.data || !after.data || after.isPlaceholderData) {
    return <p className="muted small">Walking the files…</p>;
  }
  const names = [
    ...new Set([...before.data.plans.map((p) => p.plan), ...after.data.plans.map((p) => p.plan)]),
  ];
  const totals = (view: PreviewView, plan: string): Totals =>
    view.plans.find((p) => p.plan === plan) ?? NONE;
  const delta = (a: Totals, b: Totals) => {
    const files = b.files - a.files;
    const size = b.bytes - a.bytes;
    if (!files && !size) return "no change";
    const sign = (n: number) => (n > 0 ? "+" : n < 0 ? "−" : "±");
    return `${sign(files)}${count(Math.abs(files), "file")}, ${sign(size)}${bytes(Math.abs(size))}`;
  };
  return (
    <table className="changes" aria-label="What changes per plan">
      <thead>
        <tr>
          <th>Plan</th>
          <th>Now</th>
          <th>After saving</th>
          <th>Change</th>
        </tr>
      </thead>
      <tbody>
        {names.map((plan) => {
          const a = totals(before.data!, plan);
          const b = totals(after.data!, plan);
          return (
            <tr key={plan}>
              <th scope="row">{plan}</th>
              <td>{count(a.files, "file")}, {bytes(a.bytes)}</td>
              <td>{count(b.files, "file")}, {bytes(b.bytes)}</td>
              <td data-testid={`delta-${plan}`}>{delta(a, b)}</td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

function FileDiff({ path, before, after }: { path: string; before: string; after: string }) {
  const lines = useMemo(() => hunks(diffLines(before, after)), [before, after]);
  return (
    <figure className="diff">
      <figcaption className="mono small">{path}</figcaption>
      <pre aria-label={`Changes to ${path}`}>
        {lines.map((line, idx) =>
          line.kind === "skipped" ? (
            <span key={idx} className="diff-skip">
              {`  … ${line.lines} unchanged\n`}
            </span>
          ) : (
            <span key={idx} className={`diff-${line.kind}`}>
              {`${line.kind === "added" ? "+" : line.kind === "removed" ? "−" : " "} ${line.text}\n`}
            </span>
          ),
        )}
      </pre>
    </figure>
  );
}

function ReviewDialog({
  open,
  changed,
  current,
  failing,
  onClose,
  onSaved,
}: {
  open: boolean;
  changed: ConfigText[];
  current: ConfigText[];
  failing: Checked["tests"];
  onClose: () => void;
  onSaved: (change: ConfigChange) => void;
}) {
  const act = useAct();
  const [summary, setSummary] = useState("Edited rules");
  const summaryRef = useRef(summary);
  summaryRef.current = summary;
  useEffect(() => {
    // A failure from an earlier try doesn't belong to this one.
    if (open) act.reset();
  }, [open]);
  const blocked = failing.length > 0;
  return (
    <Dialog
      open={open}
      wide
      title="Review changes"
      onClose={onClose}
      actions={
        <>
          <Button onClick={onClose}>Keep editing</Button>
          <Button
            kind="primary"
            disabled={blocked}
            busy={act.isPending}
            onClick={() =>
              act.mutate(
                { request: "config_set", files: changed, summary: summaryRef.current.trim() || null },
                {
                  onSuccess: (answer) => {
                    if (answer.response === "config_saved") onSaved(answer);
                  },
                },
              )
            }
          >
            Save
          </Button>
        </>
      }
    >
      {blocked && (
        <Notice tone="bad" title="These tests would fail, so this can't be saved">
          {failing
            .map((t) => `${t.label} ${t.path}: ${(t.problems ?? []).join("; ")}`)
            .join("\n")}
        </Notice>
      )}
      {act.error && <ErrorNotice error={act.error} />}
      <section aria-label="What changes">
        <h3>What changes</h3>
        {open && <PlanChanges changed={changed} />}
      </section>
      <section aria-label="Config changes">
        <h3>In the config</h3>
        {changed.map((file) => (
          <FileDiff
            key={file.path}
            path={file.path}
            before={current.find((c) => c.path === file.path)?.text ?? ""}
            after={file.text}
          />
        ))}
      </section>
      <Field label="Describe the change" hint="Shown in the history.">
        {(id) => <input id={id} value={summary} onChange={(e) => setSummary(e.target.value)} />}
      </Field>
    </Dialog>
  );
}
