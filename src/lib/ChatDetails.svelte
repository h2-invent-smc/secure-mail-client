<script lang="ts">
  // Detailbereich eines Raums: Thema, Mitteilungen, Angeheftetes, Mitglieder.
  import { onDestroy, untrack } from "svelte";
  import * as api from "./api";
  import ChatAvatar from "./ChatAvatar.svelte";
  import type { RoomStore } from "./chatRooms.svelte";
  import { copyText } from "./clipboard";
  import Icon from "./Icon.svelte";

  let {
    store,
    room,
    space = false,
    onshow,
    onperson,
    onclose,
  }: { store: RoomStore; room: Pick<api.ChatRoom, "id" | "name"> & { direct?: boolean }; /** Ein Space statt eines Raums. */ space?: boolean; onshow: (event: string) => void; onperson: (p: api.ChatPerson) => void; onclose: () => void } = $props();

  const MODES: [api.ChatMode, string][] = [
    ["default", "Wie im Konto"],
    ["all", "Alle Nachrichten"],
    ["mentions", "Erwähnungen und Stichwörter"],
    ["mute", "Stumm"],
  ];
  const ROLES: Record<api.ChatRole, string> = { creator: "Gründung", admin: "Admin", moderator: "Moderation", user: "Mitglied" };
  /** Mehr Zeilen erst auf Wunsch. */
  const PAGE = 50;

  let d = $state.raw<api.ChatDetails | null>(null);
  let busy = $state(false);
  let error = $state("");
  let filter = $state("");
  let limit = $state(PAGE);
  let inviting = $state("");
  let day = $state("");
  let editing = $state<{ name: string; topic: string } | null>(null);
  /** Person, deren Aktionen offen sind. */
  let chosen = $state<string | null>(null);
  /** Rückfrage: Ausschließen, Rolle abgeben oder Verlassen. */
  let ask = $state<{ text: string; yes: string; run: () => Promise<unknown> } | null>(null);

  let gone = false;
  onDestroy(() => (gone = true));
  const load = async () => (d = await api.chatDetails(room.id));
  // Kommt oder geht jemand, meldet es der Verlauf.
  const infos = $derived(store.items.filter((i) => i.kind === "info").length);
  $effect(() => {
    void infos;
    void store.touched;
    untrack(() => void load().catch((e) => (error = api.errorText(e))));
  });

  async function run(f: () => Promise<unknown>): Promise<boolean> {
    busy = true;
    error = "";
    ask = null;
    try {
      await f();
      if (!gone) await load();
      return true;
    } catch (e) {
      error = api.errorText(e);
      return false;
    } finally {
      busy = false;
    }
  }
  const fits = (m: api.ChatMember) => `${m.name} ${m.id}`.toLowerCase().includes(filter.trim().toLowerCase());
  const members = $derived(d?.members.filter(fits) ?? []);

  /** Spaces, in die ich den Raum aufnehmen darf oder die ihn enthalten. */
  const spaces = $derived.by(() => {
    // Ein Space gehört nicht in einen, den er selbst enthält.
    const below = store.spaces.find((p) => p.id === room.id)?.rooms ?? [];
    return store.spaces.filter((p) => p.id !== room.id && !below.includes(p.id) && (p.edit || p.children.includes(room.id)));
  });
  const leave = async () => {
    await api.chatLeave(room.id);
    gone = true;
    if (space) onclose();
  };

  async function invite() {
    if (await run(() => api.chatInvite(room.id, inviting))) inviting = "";
  }
  async function save() {
    const e = editing;
    if (!e || !d) return;
    const old = d.topic;
    const ok = await run(async () => {
      if (e.name.trim() !== room.name) await api.chatName(room.id, e.name);
      if (e.topic.trim() !== old) await api.chatTopic(room.id, e.topic);
    });
    if (ok) editing = null;
  }
  async function jump() {
    const t = new Date(`${day}T00:00`).getTime();
    if (!day || Number.isNaN(t)) return;
    await run(async () => onshow(await api.chatAtTime(room.id, t)));
  }
  function setRole(m: api.ChatMember, role: api.ChatRole) {
    const f = () => api.chatRole(room.id, m.id, role);
    // Wer genauso viel darf, lässt sich danach nicht mehr zurückstufen.
    if (role === "admin") ask = { text: `${m.name} zum Admin machen? Das kannst du danach nicht zurücknehmen.`, yes: "Zum Admin machen", run: f };
    else void run(f);
  }
</script>

<aside aria-label={space ? "Details zum Space" : "Details zum Raum"} data-testid="chat-details">
  <header>
    <h3>{space ? room.name : "Details"}</h3>
    <button type="button" class="iconbtn" title="Schließen" aria-label="Details schließen" onclick={onclose}><Icon name="close" /></button>
  </header>
  <div class="in">
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    {#if !d}
      {#if !error}<p class="hint" role="status">Wird geladen …</p>{/if}
    {:else}
      {#if editing}
        <form onsubmit={(e) => (e.preventDefault(), void save())}>
          {#if d.can.name}<label>Name <input bind:value={editing.name} maxlength="100" data-testid="details-name" /></label>{/if}
          {#if d.can.topic}<label>Thema <textarea rows="3" bind:value={editing.topic} maxlength="2000"></textarea></label>{/if}
          <div class="actions">
            <button type="submit" class="small" disabled={busy}>Speichern</button>
            <button type="button" class="small secondary" onclick={() => (editing = null)}>Abbrechen</button>
          </div>
        </form>
      {:else}
        {#if d.topic}<p class="topic">{d.topic}</p>{/if}
        {#if !room.direct && (d.can.name || d.can.topic)}
          <button type="button" class="link" onclick={() => (editing = { name: room.name, topic: d!.topic })} data-testid="details-bearbeiten">Name und Thema bearbeiten</button>
        {/if}
      {/if}
      <p class="hint">
        {d.public ? "Öffentlich: Jeder kann beitreten." : "Nur mit Einladung."}
        {#if d.address}<button type="button" class="link" onclick={() => copyText(d!.address!, "Adresse")}>{d.address} kopieren</button>{/if}
      </p>

      {#if !space}
        <label>
          Mitteilungen
          <select value={d.mode} disabled={busy} onchange={(e) => run(() => api.chatMode(room.id, e.currentTarget.value as api.ChatMode))} data-testid="details-mitteilungen">
            {#each MODES as [v, label] (v)}<option value={v}>{label}</option>{/each}
          </select>
        </label>
        <form class="pair" onsubmit={(e) => (e.preventDefault(), void jump())}>
          <label>Zu einem Datum springen <input type="date" bind:value={day} max={new Date().toLocaleDateString("sv-SE")} data-testid="details-datum" /></label>
          <button type="submit" class="small" disabled={busy || !day}>Zeigen</button>
        </form>

        {#if d.pinned.length}
          <section aria-labelledby="angeheftet-titel">
            <h4 id="angeheftet-titel">Angeheftet</h4>
            <ul data-testid="details-angeheftet">
              {#each d.pinned as p (p.event)}
                <li class="pin">
                  <button type="button" class="pick" title="Zur Nachricht" onclick={() => onshow(p.event)}>{#if p.sender}<b>{p.sender}</b>{/if}<span>{p.text}</span></button>
                  {#if d.can.pin}<button type="button" class="iconbtn" title="Lösen" aria-label="Angeheftete Nachricht lösen" disabled={busy} onclick={() => run(() => api.chatPin(room.id, p.event, false))}><Icon name="close" size="s" /></button>{/if}
                </li>
              {/each}
            </ul>
          </section>
        {/if}
      {/if}
      {#if spaces.length}
        <fieldset data-testid="details-spaces">
          <legend>Gehört zu</legend>
          {#each spaces as p (p.id)}
            <label class="check"><input type="checkbox" checked={p.children.includes(room.id)} disabled={busy || !p.edit} onchange={(e) => run(() => api.chatSpacePut(p.id, room.id, e.currentTarget.checked))} /> {p.name}</label>
          {/each}
        </fieldset>
      {/if}

      <section aria-labelledby="mitglieder-titel">
        <h4 id="mitglieder-titel">{d.count === 1 ? "1 Mitglied" : `${d.count} Mitglieder`}</h4>
        {#if d.can.invite}
          <form class="pair" onsubmit={(e) => (e.preventDefault(), void invite())}>
            <input bind:value={inviting} placeholder="@name:example.org" aria-label="Matrix-Adresse einladen" data-testid="details-einladen" />
            <button type="submit" class="small" disabled={busy || !inviting.trim()}>Einladen</button>
          </form>
        {/if}
        {#if d.members.length > 8}<input type="search" placeholder="Mitglieder suchen" aria-label="Mitglieder suchen" bind:value={filter} />{/if}
        <ul data-testid="details-mitglieder">
          {#each members.slice(0, limit) as m (m.id)}
            <li>
              <div class="m">
                <button type="button" class="pick who" title={m.id} onclick={() => onperson(m)}>
                  <ChatAvatar {store} id={m.id} name={m.name} uri={m.avatar} size="s" />
                  <span class="n"><span>{m.name}{m.own ? " (du)" : ""}</span>{#if m.banned || m.invited || m.role !== "user"}<span class="hint">{m.banned ? "Ausgeschlossen" : m.invited ? "Eingeladen" : ROLES[m.role]}</span>{/if}</span>
                </button>
                {#if m.kick || m.ban || m.promote}
                  <button type="button" class="iconbtn" title="Verwalten" aria-label={`${m.name} verwalten`} aria-expanded={chosen === m.id} onclick={() => (chosen = chosen === m.id ? null : m.id)} data-testid="mitglied-verwalten"><Icon name="gear" size="s" /></button>
                {/if}
              </div>
              {#if chosen === m.id}
                <div class="actions">
                  {#if m.promote}
                    <select aria-label={`Rolle von ${m.name}`} value={m.role} disabled={busy} onchange={(e) => (setRole(m, e.currentTarget.value as api.ChatRole), (e.currentTarget.value = m.role))} data-testid="mitglied-rolle">
                      <option value="user">Mitglied</option>
                      <option value="moderator">Moderation</option>
                      <option value="admin">Admin</option>
                    </select>
                  {/if}
                  {#if m.kick}<button type="button" class="small secondary" disabled={busy} onclick={() => run(() => api.chatKick(room.id, m.id))}>{m.invited ? "Einladung zurückziehen" : "Entfernen"}</button>{/if}
                  {#if m.ban && m.banned}
                    <button type="button" class="small secondary" disabled={busy} onclick={() => run(() => api.chatBan(room.id, m.id, false))}>Ausschluss aufheben</button>
                  {:else if m.ban}
                    <button type="button" class="small danger" disabled={busy} onclick={() => (ask = { text: `${m.name} dauerhaft ausschließen? Die Person kann dann nicht wieder beitreten.`, yes: "Ausschließen", run: () => api.chatBan(room.id, m.id, true) })}>Ausschließen …</button>
                  {/if}
                </div>
              {/if}
            </li>
          {/each}
        </ul>
        {#if members.length > limit}<button type="button" class="link" onclick={() => (limit += PAGE)}>Weitere anzeigen</button>{/if}
      </section>

      <button
        type="button"
        class="small danger leave"
        disabled={busy}
        onclick={() =>
          (ask = {
            text: `„${room.name}“ verlassen?${d!.public ? "" : " Zurück kommst du nur mit einer neuen Einladung."}`,
            yes: "Verlassen",
            run: leave,
          })}
        data-testid="details-verlassen">{space ? "Space" : "Raum"} verlassen …</button
      >
      {#if ask}
        <div class="ask" role="alertdialog" aria-label={ask.yes} data-testid="details-rueckfrage">
          <p>{ask.text}</p>
          <div class="actions">
            <button type="button" class="small danger" disabled={busy} onclick={() => ask && run(ask.run)} data-testid="details-ja">{ask.yes}</button>
            <button type="button" class="small secondary" onclick={() => (ask = null)}>Abbrechen</button>
          </div>
        </div>
      {/if}
    {/if}
  </div>
</aside>

<style>
  aside {
    display: flex;
    flex-direction: column;
    width: 280px;
    min-height: 0;
    flex: none;
    border-left: 1px solid var(--line);
    background: var(--bg-content);
  }
  header {
    box-sizing: border-box;
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: var(--titlebar-h);
    padding: 0 var(--sp-3) 0 var(--sp-4);
    border-bottom: 1px solid var(--line);
    background: var(--bg-toolbar);
  }
  h3,
  h4,
  p,
  ul {
    margin: 0;
  }
  h3 {
    font-size: var(--fs-m);
  }
  h4 {
    font-size: var(--fs-s);
    color: var(--text-2);
  }
  .in {
    flex: 1;
    display: grid;
    align-content: start;
    gap: var(--sp-4);
    min-height: 0;
    padding: var(--sp-4);
    overflow-y: auto;
  }
  .in > :global(*) {
    min-width: 0;
  }
  form,
  label,
  section {
    display: grid;
    gap: var(--sp-2);
    min-width: 0;
  }
  label {
    gap: var(--sp-1);
    font-size: var(--fs-s);
    color: var(--text-2);
  }
  input,
  select,
  textarea {
    box-sizing: border-box;
    width: 100%;
    min-width: 0;
  }
  .pair {
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: end;
  }
  fieldset {
    display: grid;
    gap: var(--sp-1);
    margin: 0;
    padding: 0;
    border: none;
  }
  legend {
    padding: 0 0 var(--sp-1);
    font-size: var(--fs-s);
    font-weight: 600;
    letter-spacing: normal;
    text-transform: none;
    color: var(--text-2);
  }
  .check {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    font-size: var(--fs-base);
    color: var(--text);
  }
  .check input {
    width: auto;
  }
  .topic {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  ul {
    display: grid;
    gap: 2px;
    padding: 0;
    list-style: none;
  }
  li {
    display: grid;
    gap: var(--sp-1);
    min-width: 0;
  }
  .pin,
  .m {
    display: flex;
    align-items: center;
  }
  .pick {
    flex: 1;
    display: grid;
    justify-items: start;
    height: auto;
    min-width: 0;
    padding: var(--sp-1);
    border: none;
    background: none;
    color: var(--text);
    font-weight: 400;
    text-align: left;
    overflow-wrap: anywhere;
  }
  .pick:hover {
    background: var(--bg-hover);
  }
  .pin span {
    font-size: var(--fs-s);
  }
  .who {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }
  .n {
    display: grid;
    min-width: 0;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-2);
  }
  /* Bleibt auch in einer langen Mitgliederliste im Blick. */
  .ask {
    position: sticky;
    bottom: 0;
    display: grid;
    gap: var(--sp-2);
    padding: var(--sp-3);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-m);
    background: var(--bg-content);
  }
  .link {
    justify-self: start;
    height: auto;
    min-height: 0;
    padding: 0;
    border: none;
    background: none;
    color: var(--link);
    font-size: var(--fs-s);
    text-align: left;
    overflow-wrap: anywhere;
  }
  .leave {
    justify-self: start;
  }
</style>
