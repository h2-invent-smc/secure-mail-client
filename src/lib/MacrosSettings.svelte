<script lang="ts">
  // Einstellungen → Regeln & Makros → Makros: Schritte zusammenstellen, die
  // der Nutzer später an einer oder mehreren Nachrichten auslöst.
  import { onMount } from "svelte";
  import * as api from "./api";
  import { folderLabel, splitRecipients } from "./format";
  import Icon from "./Icon.svelte";
  import { STEPS, sendsMail } from "./macros";

  // Im Formular steht der Empfänger einer Weiterleitung als Text.
  type DraftStep = Exclude<api.MacroStep, { kind: "forward" }> | { kind: "forward"; to: string; text: string };
  type Draft = { id: string; name: string; steps: DraftStep[] };

  let macros = $state<api.Macro[]>([]);
  let accounts = $state<api.Account[]>([]);
  let folders = $state<Record<string, api.Folder[]>>({});
  let labels = $state<api.Label[]>([]);
  let draft = $state<Draft | null>(null);
  let busy = $state(false);
  let confirmDelete = $state(false);
  let error = $state("");
  let info = $state("");

  const folderGroups = $derived(
    accounts
      .map((a) => ({ account: a, folders: (folders[a.id] ?? []).filter((f) => f.selectable) }))
      .filter((g) => g.folders.length > 0),
  );

  const toMacro = (d: Draft): api.Macro => ({
    ...d,
    steps: d.steps.map((s) => (s.kind === "forward" ? { ...s, to: splitRecipients(s.to) } : s)),
  });

  // Ausführung in fester Reihenfolge (Kern): markieren, senden, verschieben.
  const sends = $derived(!!draft && sendsMail(toMacro(draft)));
  const moves = $derived(!!draft?.steps.some((s) => s.kind === "move" || s.kind === "spam"));

  function edit(m: api.Macro | null) {
    draft = m
      ? { ...m, steps: m.steps.map((s) => (s.kind === "forward" ? { ...s, to: s.to.join(", ") } : { ...s })) }
      : { id: "", name: "", steps: [{ kind: "markRead" }] };
    confirmDelete = false;
    error = "";
    info = "";
  }

  async function load() {
    try {
      [macros, accounts, labels] = await Promise.all([api.macrosList(), api.listAccounts(), api.labelsList()]);
      folders = Object.fromEntries(await Promise.all(accounts.map(async (a) => [a.id, await api.listFolders(a.id)] as const)));
    } catch (e) {
      error = api.errorText(e);
    }
  }

  onMount(async () => {
    await load();
    const before = error;
    edit(macros[0] ?? null);
    error = before;
  });

  function blankStep(kind: api.MacroStep["kind"]): DraftStep {
    switch (kind) {
      case "label":
        return { kind, keyword: labels[0]?.keyword ?? "" };
      case "reply":
        return { kind, text: "" };
      case "forward":
        return { kind, to: "", text: "" };
      case "move":
        return { kind, folderId: folderGroups[0]?.folders[0]?.id ?? 0 };
      default:
        return { kind };
    }
  }

  async function run(f: () => Promise<unknown>, done: string) {
    busy = true;
    error = "";
    info = "";
    try {
      await f();
      info = done;
    } catch (e) {
      error = api.errorText(e);
    } finally {
      busy = false;
    }
  }

  async function save(e: SubmitEvent) {
    e.preventDefault();
    if (!draft) return;
    const d = toMacro($state.snapshot(draft) as Draft);
    await run(async () => {
      const saved = await api.macrosSave(d);
      await load();
      edit(macros.find((m) => m.id === saved.id) ?? saved);
    }, "Makro gespeichert.");
  }

  async function remove() {
    const id = draft?.id;
    if (!id) return;
    if (!confirmDelete) {
      confirmDelete = true;
      return;
    }
    await run(async () => {
      await api.macrosDelete(id);
      await load();
      edit(macros[0] ?? null);
    }, "Makro gelöscht.");
  }

  async function move(id: string, up: boolean) {
    await run(async () => {
      await api.macrosReorder(id, up);
      await load();
    }, "Reihenfolge geändert.");
  }
</script>

<div class="md">
  <div class="md-list">
    <h2 class="sr-only" id="makros-titel">Makros</h2>
    <ol class="items" aria-labelledby="makros-titel">
      {#each macros as m, i (m.id)}
        <li class:sel={draft?.id === m.id}>
          <button type="button" class="item" aria-current={draft?.id === m.id ? "true" : undefined} onclick={() => edit(m)}>
            <b>{m.name}</b>
            <small>{m.steps.length === 1 ? "1 Schritt" : `${m.steps.length} Schritte`}{sendsMail(m) ? " · sendet E-Mail" : ""}</small>
          </button>
          <span class="order">
            <button type="button" class="iconbtn" aria-label={`${m.name} nach oben`} disabled={busy || i === 0} onclick={() => move(m.id, true)}>
              <Icon name="chevronUp" size="s" />
            </button>
            <button type="button" class="iconbtn" aria-label={`${m.name} nach unten`} disabled={busy || i === macros.length - 1} onclick={() => move(m.id, false)}>
              <Icon name="chevronDown" size="s" />
            </button>
          </span>
        </li>
      {/each}
    </ol>
    {#if macros.length === 0}<p class="hint pad">Noch keine Makros.</p>{/if}
    <div class="md-foot">
      <button type="button" class="iconbtn" aria-label="Neues Makro" title="Neues Makro" disabled={busy || accounts.length === 0} onclick={() => edit(null)} data-testid="makro-neu">
        <Icon name="plus" />
      </button>
    </div>
  </div>

  <div class="md-detail">
    <p class="hint">
      Ein Makro läuft nie von selbst. Du wendest es an: Rechtsklick auf eine oder mehrere ausgewählte Nachrichten,
      „Makro anwenden“, oder über den Blitz über der Nachricht.
    </p>
    {#if draft}
      <form onsubmit={save} aria-label="Makro bearbeiten">
        <label>Name <input bind:value={draft.name} maxlength="100" required data-testid="makro-name" /></label>
        <fieldset>
          <legend>Schritte</legend>
          {#each draft.steps as s, i (i)}
            <div class="line">
              <select value={s.kind} aria-label={`Schritt ${i + 1}`} onchange={(e) => (draft!.steps[i] = blankStep(e.currentTarget.value as api.MacroStep["kind"]))}>
                {#each STEPS as x (x.id)}<option value={x.id}>{x.label}</option>{/each}
              </select>
              {#if s.kind === "label"}
                <select bind:value={s.keyword} aria-label={`Label zu Schritt ${i + 1}`}>
                  {#each labels as l (l.keyword)}<option value={l.keyword}>{l.name}</option>{/each}
                </select>
              {:else if s.kind === "move"}
                <select bind:value={s.folderId} aria-label={`Zielordner zu Schritt ${i + 1}`}>
                  {#each folderGroups as g (g.account.id)}
                    <optgroup label={g.account.name}>
                      {#each g.folders as f (f.id)}<option value={f.id}>{folderLabel(f)}</option>{/each}
                    </optgroup>
                  {/each}
                </select>
              {:else if s.kind === "forward"}
                <input bind:value={s.to} required placeholder="name@example.org" aria-label={`Empfänger zu Schritt ${i + 1}`} data-testid="makro-empfaenger" />
              {:else}
                <span class="grow"></span>
              {/if}
              <button type="button" class="iconbtn" aria-label={`Schritt ${i + 1} entfernen`} disabled={draft.steps.length <= 1} onclick={() => draft!.steps.splice(i, 1)}>
                <Icon name="minus" size="s" />
              </button>
            </div>
            {#if s.kind === "reply" || s.kind === "forward"}
              <textarea
                class="sub"
                rows={s.kind === "reply" ? 5 : 2}
                maxlength="10000"
                required={s.kind === "reply"}
                bind:value={s.text}
                placeholder={s.kind === "reply" ? "Text der Antwort" : "Text vor der weitergeleiteten Nachricht (freiwillig)"}
                aria-label={`Text zu Schritt ${i + 1}`}
                data-testid="makro-text"
              ></textarea>
            {/if}
          {/each}
          <button type="button" class="small secondary" disabled={draft.steps.length >= 10} onclick={() => draft!.steps.push({ kind: "markRead" })}>+ Schritt</button>
          {#if sends}
            <p class="hint" data-testid="makro-hinweis">
              Signatur und Zitat der Nachricht kommen automatisch dazu. Vor dem Senden fragt die App nach.
              {moves ? "Verschoben wird erst, wenn die E-Mail gesendet ist." : ""}
            </p>
          {/if}
          {#if labels.length === 0 && draft.steps.some((s) => s.kind === "label")}
            <p class="hint">Labels legst du an einer Nachricht über den Knopf „Labels“ an.</p>
          {/if}
        </fieldset>
        <div class="actions">
          <button type="submit" disabled={busy} data-testid="makro-speichern">Speichern</button>
          {#if draft.id}
            <button type="button" class="danger" disabled={busy} onclick={remove}>{confirmDelete ? "Wirklich löschen" : "Löschen …"}</button>
          {/if}
        </div>
      </form>
    {/if}
    {#if info}<p class="info" role="status">{info}</p>{/if}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
  </div>
</div>

<style>
  .md {
    display: grid;
    grid-template-columns: 220px 1fr;
    grid-template-rows: minmax(0, 1fr);
    flex: 1 1 0;
    min-height: 260px;
  }
  .md-list {
    border-right: 1px solid var(--line);
    background: var(--bg-sidebar);
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .md-detail {
    min-height: 0;
    overflow-y: auto;
    padding: var(--sp-4) var(--sp-5);
    display: grid;
    align-content: start;
    gap: var(--sp-3);
    min-width: 0;
  }
  .md-detail > .hint {
    margin: 0;
    max-width: 560px;
  }
  .md-foot {
    border-top: 1px solid var(--line);
    padding: var(--sp-1) var(--sp-2);
  }
  .pad {
    padding: 0 var(--sp-3);
  }
  ol.items {
    list-style: none;
    margin: 0;
    padding: var(--sp-2);
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: grid;
    align-content: start;
    gap: 2px;
  }
  ol.items li {
    display: flex;
    align-items: center;
    border-radius: var(--radius-s);
  }
  ol.items li.sel {
    background: var(--sel-bg);
    color: var(--on-accent);
  }
  .item {
    all: unset;
    flex: 1;
    min-width: 0;
    display: grid;
    padding: 6px var(--sp-2);
    cursor: pointer;
    overflow-wrap: anywhere;
  }
  .item:focus-visible {
    outline: 2px solid var(--focus);
  }
  .item small {
    color: inherit;
    opacity: 0.8;
  }
  .order {
    display: flex;
  }
  li.sel .order :global(.iconbtn) {
    color: var(--on-accent);
  }
  form {
    display: grid;
    gap: var(--sp-3);
    max-width: 560px;
  }
  .line {
    display: flex;
    gap: var(--sp-2);
    align-items: center;
  }
  .line input,
  .line select:nth-child(2) {
    flex: 1;
    min-width: 0;
  }
  .sub {
    width: 100%;
    box-sizing: border-box;
    resize: vertical;
  }
  .grow {
    flex: 1;
  }
  .actions {
    display: flex;
    gap: var(--sp-2);
  }
</style>
