<script lang="ts">
  // Ein Raum: Kopf, Verlauf und Eingabe. Nachrichten sind fremder Text und
  // erscheinen nur als Text, nie als HTML.
  import { onDestroy, tick, untrack } from "svelte";
  import { chatReads } from "./chatReads.svelte";
  import * as api from "./api";
  import ChatActions from "./ChatActions.svelte";
  import ChatAvatar from "./ChatAvatar.svelte";
  import ChatConference from "./ChatConference.svelte";
  import ChatContent from "./ChatContent.svelte";
  import ChatFile from "./ChatFile.svelte";
  import ChatForward from "./ChatForward.svelte";
  import ChatMentions from "./ChatMentions.svelte";
  import ChatPerson from "./ChatPerson.svelte";
  import ChatPicks from "./ChatPicks.svelte";
  import ChatReactions from "./ChatReactions.svelte";
  import ChatReport from "./ChatReport.svelte";
  import type { RoomStore } from "./chatRooms.svelte";
  import ChatViewer from "./ChatViewer.svelte";
  import { copyText } from "./clipboard";
  import EmojiPicker from "./EmojiPicker.svelte";
  import Icon from "./Icon.svelte";
  import LinkConfirm from "./LinkConfirm.svelte";
  import Loading from "./Loading.svelte";

  let {
    store,
    room,
    onevent = () => {},
  }: { store: RoomStore; room: api.ChatRoom; /** Neuer Termin mit diesem Inhalt. */ onevent?: (d: { title: string; note: string }) => void } = $props();

  /** So nah am Rand gilt als „ganz unten“ bzw. „ganz oben“. */
  const EDGE = 80;
  /** Nachrichten derselben Person in dieser Zeit stehen zusammen. */
  const GROUP = 5 * 60_000;
  /** So oft lädt der Sprung zur ersten ungelesenen Nachricht höchstens nach. */
  const MAX_JUMP = 25;

  let scroller = $state<HTMLElement | null>(null);
  let field = $state<HTMLTextAreaElement | null>(null);
  // Der Raum wechselt nur mit der ganzen Komponente ({#key}).
  const id = untrack(() => room.id);
  /** Fundstelle, bei der der Verlauf beginnt; `null`: Er zeigt das Ende. */
  const at = untrack(() => store.at);
  /** Nur dieser Thread ist zu sehen. Gelesen und Entwürfe gehören zum Raum. */
  const thread = untrack(() => store.thread);
  let placed = at === null;
  let latest = $state(at === null);
  let text = $state(untrack(() => (thread ? "" : (store.drafts.get(room.id) ?? ""))));
  let picker = $state(false);
  let older = $state(false);
  let ended = $state(false);
  let below = $state(at === null);
  /** Stelle, die zuletzt bekannt war: Nur was davon abweicht, hat jemand gescrollt. */
  let last = 0;
  let sending = false;
  /** Angeklickter Link, bis er bestätigt ist. */
  let link = $state<{ key: string; n: number; href: string } | null>(null);
  let forward = $state<api.ChatMessage | null>(null);
  /** Angemeldet bei Meetling: Konferenzen sind möglich. */
  let meetling = $state(false);
  let conference = $state(false);
  void Promise.resolve()
    .then(() => api.meetlingGet())
    .then((s) => (meetling = !!s?.url))
    .catch(() => {});
  let person = $state<api.ChatPerson | null>(null);
  let report = $state<api.ChatMessage | null>(null);
  /** Groß angezeigte Datei. */
  let viewed = $state<api.ChatMessage | null>(null);
  let replying = $state.raw<api.ChatMessage | null>(null);
  let editing = $state.raw<api.ChatMessage | null>(null);
  /** Für welche Nachricht die Emoji-Auswahl offen ist. */
  let reacting = $state.raw<api.ChatMessage | null>(null);
  export const showPerson = (p: api.ChatPerson) => (person = p);
  /** Angefangener Text, solange eine andere Nachricht bearbeitet wird. */
  let before = "";
  /** Kurz hervorgehobene Nachricht. */
  let flash = $state<string | null>(null);
  let caret = $state(0);
  let mentions = $state<ReturnType<typeof ChatMentions> | null>(null);
  /** Gewählter Namensvorschlag. */
  let option = $state<string | null>(null);
  /** Beim Öffnen ungelesen; 0, sobald die Stelle zu sehen war. */
  let missed = $state(untrack(() => (at || thread ? 0 : room.unread)));
  let jumping = $state(false);

  const items = $derived(store.items);
  const started = $derived(items.some((i) => i.kind === "start"));

  const day = (t: number) => {
    const d = new Date(t);
    const now = new Date();
    const days = Math.round((new Date(now).setHours(0, 0, 0, 0) - new Date(d).setHours(0, 0, 0, 0)) / 86_400_000);
    if (days === 0) return "Heute";
    if (days === 1) return "Gestern";
    return d.toLocaleDateString("de-DE", {
      weekday: "long",
      day: "numeric",
      month: "long",
      year: d.getFullYear() === now.getFullYear() ? undefined : "numeric",
    });
  };
  const time = (t: number) => new Date(t).toLocaleTimeString("de-DE", { hour: "2-digit", minute: "2-digit" });

  const joined = (a: api.ChatItem | undefined, b: api.ChatItem | undefined) =>
    a?.kind === "message" && b?.kind === "message" && a.sender.id === b.sender.id && Math.abs(b.time - a.time) < GROUP;
  const delivery = (m: api.ChatMessage) => (m.delivery === "sending" ? "wird gesendet …" : m.seen ? "gelesen" : "");

  // Wer unten steht, bleibt unten. Wer weiter oben liest, behält die Stelle,
  // auch wenn darüber Älteres erscheint.
  $effect.pre(() => {
    void items;
    const el = scroller;
    if (!el) return;
    untrack(() => track(el));
    const fromEnd = el.scrollHeight - el.scrollTop;
    const top = el.scrollTop;
    const first = untrack(() => firstVisible(el));
    void tick().then(() => {
      if (!placed) place(el);
      else {
        track(el);
        if (untrack(() => below) && latest) move(el, el.scrollHeight);
        else if (first?.el.isConnected) move(el, el.scrollTop + first.el.getBoundingClientRect().top - first.y);
        else if (top < EDGE) move(el, el.scrollHeight - fromEnd);
      }
      seen();
      checkMissed();
      fill();
    });
  });

  /** Setzt die Stelle nur, wenn sie sich ändert: Sonst bräche eine laufende
   * Scrollbewegung ab. */
  function move(el: HTMLElement, top: number) {
    if (Math.abs(Math.min(top, el.scrollHeight - el.clientHeight) - el.scrollTop) >= 1) el.scrollTop = top;
    last = el.scrollTop;
  }
  /** Wer nach oben scrollt, bleibt dort, auch nach wenigen Pixeln. Sonst zöge
   * die nächste Änderung im Verlauf wieder ans Ende. */
  function track(el: HTMLElement) {
    const top = el.scrollTop;
    const left = el.scrollHeight - top - el.clientHeight;
    if (top < last) below = left < 2;
    else if (top > last) below = left < EDGE;
    last = top;
  }

  /** Zeigt die Fundstelle in der Mitte. */
  function place(el: HTMLElement) {
    const hit = el.querySelector<HTMLElement>(".hit");
    if (!hit) return;
    placed = true;
    const [a, b] = [hit.getBoundingClientRect(), el.getBoundingClientRect()];
    el.scrollTop += a.top - b.top - Math.max(0, (b.height - a.height) / 2);
  }

  // Warnung und ausgewählte Dateien nehmen unten Platz weg.
  $effect(() => {
    void store.changed;
    void store.picks;
    const el = scroller;
    if (el && untrack(() => below && latest)) move(el, el.scrollHeight);
  });

  function firstVisible(el: HTMLElement) {
    const top = el.getBoundingClientRect().top;
    for (const c of el.querySelectorAll<HTMLElement>("[data-key]")) {
      const r = c.getBoundingClientRect();
      if (r.bottom > top) return { el: c, y: r.top };
    }
    return null;
  }

  /** Marke „Neu“ oder, wenn der Server keine kennt, die erste der `missed`
   * letzten fremden Nachrichten. `null`: noch nicht geladen. */
  function firstUnread(): HTMLElement | null {
    const mark = scroller?.querySelector<HTMLElement>(".new");
    if (mark) return mark;
    if (!started && !ended) return null;
    const all = scroller?.querySelectorAll<HTMLElement>(".msg:not(.own)") ?? [];
    return all[Math.max(0, all.length - missed)] ?? null;
  }
  function checkMissed() {
    if (!missed || jumping || !scroller) return;
    const top = scroller.querySelector(".new")?.getBoundingClientRect().top;
    if (top !== undefined && top >= scroller.getBoundingClientRect().top) missed = 0;
  }
  /** Springt zur ersten ungelesenen Nachricht und lädt bis dorthin nach. */
  async function jump() {
    jumping = true;
    below = false;
    for (let n = 0; n < MAX_JUMP && !firstUnread(); n++) {
      if (older) await new Promise((r) => setTimeout(r, 100));
      else if (!(await more(false))) break;
    }
    await tick();
    const el = firstUnread() ?? scroller?.querySelector<HTMLElement>("[data-key]");
    if (el && scroller) {
      scroller.scrollTop += el.getBoundingClientRect().top - scroller.getBoundingClientRect().top - EDGE;
      scroller.focus();
    }
    missed = 0;
    jumping = false;
  }

  function onscroll() {
    if (!scroller) return;
    track(scroller);
    seen();
    checkMissed();
    fill();
  }

  /** Lädt Älteres, solange der Anfang sichtbar ist. */
  function fill() {
    if (!scroller || older || !placed || store.loading || store.error) return;
    const left = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight;
    if (!latest && left < EDGE * 3) void newer();
    else if (!ended && !started && scroller.scrollTop < EDGE * 3) void more();
  }

  // Der Anfang des Verlaufs kann vor der Antwort auf das Öffnen da sein. Füllt
  // er das Fenster nicht, kann auch niemand scrollen: dann hier nachladen.
  $effect(() => {
    if (!store.loading) untrack(fill);
  });
  // Nach einer Lücke, z. B. ohne Netz, beginnt der Verlauf wieder am Ende.
  let whole = false;
  $effect.pre(() => {
    if (whole && !started) ended = false;
    whole = started;
  });

  async function more(again = true): Promise<boolean> {
    older = true;
    const ok = await store.act(async (r) => (ended = await api.chatRoomOlder(r)));
    await tick();
    older = false;
    if (ok && again) fill();
    return ok;
  }

  /** Lädt nach einer Fundstelle weiter bis zum Ende. */
  async function newer() {
    older = true;
    const ok = await store.act(async (r) => (latest = await api.chatRoomNewer(r)));
    await tick();
    older = false;
    if (ok) fill();
  }

  // Gelesen ist nur, was wirklich zu sehen war: Fenster vorn, Verlauf unten.
  let reading = false;
  function seen() {
    if (at || thread || reading || !below || !document.hasFocus() || !(room.unread || room.mentioned) || !items.length) return;
    reading = true;
    const time = room.time;
    void api
      .chatRoomRead(id)
      .then(() => chatReads.add(id, time))
      .catch(() => {})
      .finally(() => (reading = false));
  }
  $effect(() => {
    void room.unread;
    untrack(seen);
  });

  // Entwürfe liegen im Tresor; geladen wird, sobald der Raum offen ist.
  let restored = $state(untrack(() => thread !== null || store.drafts.has(room.id)));
  $effect(() => {
    if (restored || store.loading) return;
    restored = true;
    void store.loadDraft(id).then((d) => {
      if (!text) text = d;
    });
  });
  $effect(() => {
    const t = text;
    if (editing || thread) return;
    if (t || untrack(() => store.drafts.get(id))) store.setDraft(id, t);
  });
  onDestroy(() => store.saveDraft(id));
  $effect(() => field?.focus());
  // Das Feld wächst mit dem Text bis zur Grenze in CSS.
  $effect(() => {
    void text;
    if (!field) return;
    field.style.height = "auto";
    field.style.height = `${field.scrollHeight}px`;
  });

  async function send() {
    const t = text;
    const [e, to] = [editing, replying?.event ?? null];
    const files = e ? [] : store.picks.map((p) => p.id);
    if (sending || !(t.trim() || files.length || e?.file)) return;
    sending = true;
    typed(false);
    if (e) {
      if ((t === e.text || (await store.act((r) => api.chatEdit(r, e.key, t)))) && editing === e) leave();
      sending = false;
      return;
    }
    below = true;
    if (await store.act((r) => (files.length ? api.chatSendFiles(r, files, t, to) : api.chatSend(r, t, to)))) {
      store.picks = store.picks.filter((p) => !files.includes(p.id));
      if (text === t) text = "";
      if (replying?.event === to) replying = null;
      if (at) toEnd();
    }
    sending = false;
  }

  function answer(m: api.ChatMessage) {
    if (editing) leave();
    replying = m;
    field?.focus();
  }
  function edit(m: api.ChatMessage) {
    if (!editing) before = text;
    replying = null;
    editing = m;
    text = m.text;
    void tick().then(() => (field?.focus(), field?.setSelectionRange(text.length, text.length)));
  }
  /** Beendet Antworten oder Bearbeiten; der angefangene Text kommt zurück. */
  function leave() {
    replying = null;
    if (!editing) return;
    editing = null;
    text = before;
    field?.focus();
  }
  const react = (m: api.ChatMessage, key: string) => {
    reacting = null;
    void store.act((r) => api.chatReact(r, m.key, key));
  };

  function plan(m: api.ChatMessage) {
    const first = m.text.split("\n").find((l) => l.trim())?.trim() ?? "";
    const title = first.length > 100 ? `${first.slice(0, 99)}…` : first;
    const when = new Date(m.time).toLocaleString("de-DE", { dateStyle: "medium", timeStyle: "short" });
    onevent({ title, note: `${m.text.slice(0, 8000)}\n\nAus dem Chat: ${m.sender.name}, ${room.name}, ${when}` });
  }

  async function pin(m: api.ChatMessage) {
    const event = m.event;
    if (event && (await store.act((r) => api.chatPin(r, event, true)))) store.touched++;
  }

  /** Zeigt eine Nachricht: im geladenen Verlauf oder vom Server. */
  let fading: ReturnType<typeof setTimeout> | undefined;
  export async function show(event: string) {
    const m = items.find((i) => i.kind === "message" && i.event === event);
    const el = m && [...(scroller?.querySelectorAll<HTMLElement>("[data-key]") ?? [])].find((e) => e.dataset.key === m.key);
    if (!el) return void store.open(id, event);
    flash = event;
    el.scrollIntoView?.({ block: "center" });
    clearTimeout(fading);
    fading = setTimeout(() => (flash = null), 2000);
  }

  // Tippanzeige: Der Kern begrenzt, wie oft der Server davon hört.
  const PAUSE = 5000;
  let told = false;
  let pause: ReturnType<typeof setTimeout> | undefined;
  function typed(on: boolean) {
    clearTimeout(pause);
    if (on) pause = setTimeout(() => typed(false), PAUSE);
    if (!on && !told) return;
    told = on;
    void api.chatTyping(id, on).catch(() => {});
  }
  onDestroy(() => (clearTimeout(fading), typed(false)));
  const writing = $derived.by(() => {
    const l = store.writers.map((p) => p.name);
    if (l.length === 0) return "";
    if (l.length === 1) return `${l[0]} schreibt`;
    return l.length === 2 ? `${l[0]} und ${l[1]} schreiben` : "Mehrere Personen schreiben";
  });

  // Reaktionen nennen nur Adressen; die Namen kommen aus der Mitgliederliste.
  $effect(() => {
    if (items.some((i) => i.kind === "message" && i.reactions.length)) void store.loadMembers();
  });
  const names = $derived(new Map(store.members?.people.map((p) => [p.id, p.name])));
  const name = (u: string) => (u === store.members?.me ? "Du" : (names.get(u) ?? u));

  // Der Kern nimmt abgelegte Dateien für diesen Raum an.
  $effect(() => {
    if (room.invited) return;
    void api.chatDrop(id).catch(() => {});
    return () => void api.chatDrop(null).catch(() => {});
  });
  function onpaste(e: ClipboardEvent) {
    const f = [...(e.clipboardData?.files ?? [])].find((f) => f.type.startsWith("image/"));
    // Mit Text dabei, z. B. aus einer Tabelle, gilt der Text.
    if (!f || e.clipboardData?.getData("text/plain")) return;
    e.preventDefault();
    void store.pick(async (r) => api.chatPaste(r, new Uint8Array(await f.arrayBuffer())));
  }
  /** Bei einer Fundstelle kommt Neues nicht von selbst: Raum am Ende öffnen. */
  function toEnd() {
    if (at) void store.open(id);
    else scroller?.scrollTo({ top: scroller.scrollHeight });
  }
  async function declineAndBlock() {
    const who = room.inviter?.id;
    if (!who || (await store.act(() => api.chatBlock(who, true)))) await store.decline();
  }
  async function openLink() {
    const l = link;
    link = null;
    if (l) await store.act((r) => api.chatOpenLink(r, l.key, l.n));
  }
  function outside(e: PointerEvent) {
    if (!(e.target as Element).closest?.(".pop, [data-testid=emoji]")) picker = !!(reacting = null);
  }
  const moved = () => (caret = field?.selectionStart ?? 0);
  function oninput() {
    moved();
    if (!editing) typed(!!text.trim());
  }
  async function mention(from: number, to: number, label: string) {
    text = `${text.slice(0, from)}${label} ${text.slice(to)}`;
    await tick();
    field?.focus();
    field?.setSelectionRange(from + label.length + 1, from + label.length + 1);
    moved();
  }
  function onkeydown(e: KeyboardEvent) {
    if (mentions?.key(e)) return;
    if (e.key === "Escape" && (editing || replying)) return void (e.preventDefault(), e.stopPropagation(), leave());
    if (e.key === "ArrowUp" && !text && !editing) {
      const last = [...items].reverse().find((i) => i.kind === "message" && i.editable && i.event !== null);
      if (last?.kind === "message") return void (e.preventDefault(), edit(last));
    }
    // Während einer Zeichenauswahl (IME) gehört Enter dieser.
    if (e.key !== "Enter" || e.shiftKey || e.isComposing) return;
    e.preventDefault();
    void send();
  }
  async function insert(emoji: string) {
    const at = field?.selectionStart ?? text.length;
    text = text.slice(0, at) + emoji + text.slice(field?.selectionEnd ?? at);
    picker = false;
    await tick();
    field?.focus();
    field?.setSelectionRange(at + emoji.length, at + emoji.length);
  }
</script>

<svelte:window onfocus={seen} onresize={fill} onpointerdown={outside} />

<section class="room" aria-label={room.name}>
  <header data-tauri-drag-region>
    {#if thread}
      <button type="button" class="iconbtn" title="Zurück zum Raum" aria-label="Zurück zum Raum" onclick={() => store.open(id)} data-testid="thread-zurueck"><Icon name="chevronLeft" /></button>
    {:else}
      <ChatAvatar {store} id={room.id} name={room.name} uri={room.avatar} />
    {/if}
    <div class="t">
      <h2>{thread ? "Thread" : room.name}</h2>
      {#if thread}
        <span class="enc" class:ok={room.encrypted}><Icon name={room.encrypted ? "lock" : "unlock"} size="s" /> {room.name}</span>
      {:else if room.encrypted}
        <span class="enc ok"><Icon name="lock" size="s" /> Ende-zu-Ende verschlüsselt</span>
      {:else if !room.invited}
        <span class="enc"><Icon name="unlock" size="s" /> Nicht verschlüsselt</span>
      {/if}
    </div>
    {#if !room.invited && !thread}
      {@const label = room.favourite ? "Aus Favoriten entfernen" : "Zu Favoriten hinzufügen"}
      <button type="button" class="iconbtn" class:fav={room.favourite} title={label} aria-label={label} onclick={() => store.act((r) => api.chatFavourite(r, !room.favourite))} data-testid="chat-favorit"><Icon name="star" /></button>
    {/if}
    {#if meetling && !room.invited && !thread}
      <button type="button" class="iconbtn" title="Meetling-Konferenz starten" aria-label="Meetling-Konferenz starten" onclick={() => (conference = true)} data-testid="chat-konferenz"><Icon name="video" /></button>
    {/if}
    {#if !room.invited}
      <button type="button" class="iconbtn info-btn" title="Details zum Raum" aria-label="Details zum Raum" aria-pressed={store.details === "room"} onclick={() => (store.details = store.details === "room" ? null : "room")} data-testid="chat-details-knopf"><Icon name="pane" /></button>
    {/if}
  </header>

  {#if room.invited}
    <div class="invite">
      <h3>Einladung</h3>
      <p>{room.inviter ? `${room.inviter.name} (${room.inviter.id}) lädt dich ${room.space ? "in einen Space " : ""}ein.` : "Du bist eingeladen."}</p>
      {#if room.space}<p>Ein Space fasst Räume zusammen. Den Räumen darin trittst du einzeln bei.</p>{/if}
      <p class="hint">Namen sind frei wählbar. Prüfe die Adresse, wenn du die Person nicht erwartest.</p>
      {#if store.error}<p class="error" role="alert">{store.error}</p>{/if}
      <div class="btns">
        <button type="button" class="secondary" onclick={() => store.decline()}>Ablehnen</button>
        <button type="button" class="secondary" onclick={declineAndBlock}>Ablehnen und blockieren</button>
        <button type="button" class="primary" onclick={() => store.accept()}>Annehmen</button>
      </div>
    </div>
  {:else}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div class="scroll" bind:this={scroller} {onscroll} onpointerenter={() => store.loadMembers()} onfocusin={() => store.loadMembers()} tabindex="0" role="log" aria-label="Verlauf" data-testid="chat-verlauf">
      {#if store.loading || older}<div class="older"><Loading text="Nachrichten werden geladen …" /></div>{/if}
      {#each items as i, n (i.key)}
        {#if i.kind === "message"}
          {@const head = !joined(items[n - 1], i)}
          {@const foot = !joined(i, items[n + 1])}
          <div class="msg" class:own={i.own} class:mentioned={i.mentioned} class:hit={i.event !== null && i.event === (flash ?? at)} class:head data-key={i.key}>
            {#if !i.own}
              <span class="who">{#if head}<button type="button" class="face" tabindex="-1" aria-hidden="true" onclick={() => (person = i.sender)}><ChatAvatar {store} id={i.sender.id} name={i.sender.name} uri={i.sender.avatar} size="s" /></button>{/if}</span>
            {/if}
            <div class="body">
              {#if head && !i.own}<button type="button" class="name" title={i.sender.id} onclick={() => (person = i.sender)} data-testid="chat-absender">{i.sender.name}</button>{/if}
              {#if i.file}<ChatFile room={id} message={i} onopen={() => (viewed = i)} />{/if}
              {#if !i.file || i.text || i.reply}<div class="bubble {i.style}" class:big={i.big} class:failed={i.delivery === "failed"}>
                {#if i.reply}<button type="button" class="reply" title="Zur Nachricht" onclick={() => i.reply && show(i.reply.event)} data-testid="chat-zitat"><b>{i.reply.name ?? "Antwort"}</b><span>{i.reply.text ?? "Nachricht nicht geladen"}</span></button>{/if}
                {#if i.content && !i.big}
                  {#if i.style === "emote"}<span class="text">{i.own ? "Du" : i.sender.name}</span>{/if}
                  <ChatContent nodes={i.content} onlink={(e) => (link = { key: i.key, n: e.n ?? 0, href: e.href ?? "" })} oncopy={(c) => copyText(c, "Code")} />
                {:else}
                  <span class="text">{#if i.style === "emote"}{i.own ? "Du" : i.sender.name}&nbsp;{/if}{i.text}</span>
                {/if}
              </div>{/if}
              {#if link?.key === i.key}
                <div class="open">
                  <LinkConfirm href={link.href} pending onask={() => {}} onconfirm={openLink} oncancel={() => (link = null)} askTestid="chat-link-oeffnen" confirmTestid="chat-link-ja" />
                </div>
              {/if}
              {#if i.reactions.length}<ChatReactions reactions={i.reactions} {name} onreact={(k) => react(i, k)} />{/if}
              {#if !thread && i.event && i.replies}
                <button type="button" class="thread" onclick={() => store.open(id, null, i.event)} data-testid="chat-thread"><Icon name="thread" size="s" /> {i.replies === 1 ? "1 Antwort" : `${i.replies} Antworten`}</button>
              {:else if !thread && i.thread}
                <button type="button" class="thread" onclick={() => store.open(id, null, i.thread)} data-testid="chat-thread"><Icon name="thread" size="s" /> Aus einem Thread</button>
              {/if}
              {#if i.mentioned}<span class="sr-only">Du wurdest erwähnt</span>{/if}
              {#if i.warning}<span class="meta warn"><Icon name="warning" size="s" /> {i.warning}</span>{/if}
              {#if i.delivery === "failed"}
                <div class="meta bad" role="alert">
                  <span>Nicht gesendet. {i.error}</span>
                  <button type="button" class="link" onclick={() => store.act((r) => api.chatSendRetry(r, i.key))}>Erneut senden</button>
                  <button type="button" class="link" onclick={() => store.act((r) => api.chatSendDiscard(r, i.key))}>Verwerfen</button>
                </div>
              {:else if foot || i.edited || i.delivery === "sending"}
                <span class="meta">{[time(i.time), i.edited ? "bearbeitet" : "", delivery(i)].filter(Boolean).join(" · ")}</span>
              {/if}
            </div>
            {#if i.style !== "placeholder"}
              <ChatActions
                message={i}
                redact={store.members?.redact}
                pin={store.members?.pin}
                onreact={(k) => react(i, k)}
                onmore={() => (reacting = i)}
                onreply={() => answer(i)}
                onthread={thread ? null : () => store.open(id, null, i.thread ?? i.event)}
                onedit={() => edit(i)}
                ondelete={() => store.act((r) => api.chatDelete(r, i.key))}
                onpin={() => pin(i)}
                onforward={() => (forward = i)}
                onevent={() => plan(i)}
                onreport={() => (report = i)}
              />
            {/if}
          </div>
        {:else if i.kind === "day"}
          <div class="day" data-key={i.key}><span>{day(i.time)}</span></div>
        {:else if i.kind === "info"}
          <p class="info" data-key={i.key} title={time(i.time)}>{i.text}</p>
        {:else if i.kind === "unread"}
          <div class="new" data-key={i.key}><span>Neu</span></div>
        {:else if i.kind === "start"}
          <p class="info" data-key={i.key}>{thread ? "Anfang des Threads" : "Anfang des Raums"}</p>
        {/if}
      {/each}
    </div>
    {#each store.changed as [p, how] (p.id)}
      <div class="changed" role="alert" data-testid="chat-identitaet">
        <span>
          <Icon name="warning" size="s" />
          {#if how === "broken"}
            Die Identität von <b>{p.name}</b> hat sich geändert, obwohl du sie bestätigt hattest. Verschlüsselte Nachrichten gehen erst wieder raus, wenn du entscheidest.
          {:else}
            Die Identität von <b>{p.name}</b> hat sich geändert. Das passiert nach dem Zurücksetzen oder wenn sich jemand anderes ausgibt.
          {/if}
        </span>
        <span class="btns">
          <button type="button" class="link" onclick={() => store.act(() => api.chatCompareStart(p.id))} data-testid="identitaet-vergleichen">Neu vergleichen</button>
          <button type="button" class="link" onclick={() => store.act(() => api.chatKnownAccept(p.id))} data-testid="identitaet-annehmen">{how === "broken" ? "Ohne Vergleich fortfahren" : "Verstanden"}</button>
        </span>
      </div>
    {/each}
    {#if missed > 0}
      <button type="button" class="jump" disabled={jumping} onclick={jump} data-testid="chat-sprung">
        <Icon name="chevronUp" size="s" /> {jumping ? "Wird geladen …" : missed === 1 ? "1 ungelesene Nachricht" : `${missed} ungelesene Nachrichten`}
      </button>
    {/if}
    {#if !below || at}
      <button type="button" class="down" title="Zum Ende" aria-label="Zum Ende" onclick={toEnd} data-testid="chat-ende">
        <Icon name="chevronDown" />
      </button>
    {/if}
    {#if store.error}
      <p class="error" role="alert">
        {store.error}
        <button type="button" class="link" onclick={() => ((store.error = ""), fill())}>Erneut versuchen</button>
      </p>
    {/if}
    <p class="typing" aria-live="polite" data-testid="chat-tippt">{#if writing}<span class="writer">{writing}</span><span class="sr-only">{" …"}</span><span class="dots" aria-hidden="true"><i></i><i></i><i></i></span>{/if}</p>
    <div class="compose">
      {#if reacting}
        <div class="pop"><EmojiPicker onpick={(e) => reacting && react(reacting, e)} onclose={() => ((reacting = null), field?.focus())} /></div>
      {:else if picker}<div class="pop"><EmojiPicker onpick={insert} onclose={() => ((picker = false), field?.focus())} /></div>{/if}
      {#if editing || replying}
        {@const m = editing ?? replying!}
        <div class="about" data-testid="chat-bezug">
          <Icon name={editing ? "edit" : "reply"} size="s" />
          <span><b>{editing ? "Nachricht bearbeiten" : `Antwort an ${m.own ? "dich" : m.sender.name}`}</b><span class="line">{m.text || m.file?.name}</span></span>
          <button type="button" class="iconbtn" title="Abbrechen (Esc)" aria-label="Abbrechen" onclick={leave}><Icon name="close" size="s" /></button>
        </div>
      {/if}
      <ChatMentions bind:this={mentions} bind:active={option} {store} room={room.id} {text} {caret} onpick={mention} />
      {#if !editing}<ChatPicks picks={store.picks} onremove={(n) => store.unpick(n)} />{/if}
      <div class="field">
        <button type="button" class="iconbtn" title="Dateien senden" aria-label="Dateien senden" onclick={() => store.pick(api.chatPick)} data-testid="chat-anhang"><Icon name="plus" /></button>
        <textarea
          rows="1"
          bind:this={field}
          bind:value={text}
          {onkeydown}
          {onpaste}
          {oninput}
          onkeyup={moved}
          onclick={moved}
          aria-controls={option ? "erwaehnungen" : undefined}
          aria-activedescendant={option ?? undefined}
          placeholder={thread ? "Im Thread antworten" : `Nachricht an ${room.name}`}
          aria-label={thread ? "Im Thread antworten" : `Nachricht an ${room.name}`}
          data-testid="chat-eingabe"
        ></textarea>
        <button type="button" class="iconbtn" title="Emoji einfügen" aria-label="Emoji einfügen" aria-expanded={picker} onclick={() => (picker = !picker)} data-testid="emoji">
          <Icon name="smile" />
        </button>
        <button type="button" class="send" title={editing ? "Speichern (Enter)" : "Senden (Enter)"} aria-label={editing ? "Speichern" : "Senden"} disabled={!text.trim() && (editing ? !editing.file : !store.picks.length)} onclick={send}><Icon name="sent" /></button>
      </div>
      <span class="hint">Enter sendet, Umschalt + Enter beginnt eine neue Zeile, Markdown wird formatiert</span>
    </div>
  {/if}
</section>

{#if viewed}<ChatViewer room={id} message={viewed} onclose={() => (viewed = null)} />{/if}
{#if forward}<ChatForward {store} {room} message={forward} onclose={() => (forward = null)} />{/if}
{#if conference}<ChatConference {room} onclose={() => (conference = false)} />{/if}
{#if report}<ChatReport {room} message={report} onclose={() => (report = null)} />{/if}
{#if person}<ChatPerson {store} {person} onclose={() => (person = null)} />{/if}

<style>
  .room {
    position: relative;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    height: 100%;
  }
  header {
    box-sizing: border-box;
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    height: var(--titlebar-h);
    padding: 0 var(--sp-4);
    border-bottom: 1px solid var(--line);
    background: var(--bg-toolbar);
  }
  .t {
    flex: 1;
    min-width: 0;
  }
  h2 {
    margin: 0;
    font-size: var(--fs-m);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .enc {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    font-size: var(--fs-s);
    color: var(--text-2);
  }
  .fav {
    color: var(--cal-yellow);
  }
  .fav :global(path) {
    fill: currentColor;
  }
  .enc.ok {
    color: var(--ok);
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--sp-3) var(--sp-4);
    overflow-anchor: none;
  }
  .changed {
    display: grid;
    gap: var(--sp-1);
    padding: var(--sp-2) var(--sp-4);
    border-top: 1px solid var(--line);
    background: var(--warn-bg);
    color: var(--warn);
    font-size: var(--fs-s);
    overflow-wrap: anywhere;
  }
  .changed .btns {
    display: flex;
    gap: var(--sp-3);
  }
  .thread {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-1);
    height: auto;
    min-height: 0;
    padding: 2px 0;
    border: none;
    background: none;
    color: var(--link);
    font-size: var(--fs-s);
  }
  .own .thread {
    align-self: flex-end;
    justify-self: end;
  }
  .older {
    display: grid;
    place-items: center;
    padding: var(--sp-2);
  }
  .msg {
    display: flex;
    gap: var(--sp-2);
    margin-top: 2px;
  }
  .msg.head {
    margin-top: var(--sp-3);
  }
  .own {
    justify-content: flex-end;
  }
  .who {
    flex: none;
    width: 28px;
  }
  .body {
    display: grid;
    gap: 2px;
    justify-items: start;
    min-width: 0;
    max-width: min(75%, 640px);
  }
  .own .body {
    justify-items: end;
  }
  .face {
    display: block;
    min-height: 0;
    padding: 0;
    border: none;
    background: none;
  }
  .open {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--sp-2);
    max-width: 100%;
  }
  .name {
    min-height: 0;
    padding: 0;
    border: none;
    background: none;
    color: var(--text);
    text-align: left;
    font-size: var(--fs-s);
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  .bubble {
    display: grid;
    min-width: 0;
    max-width: 100%;
    box-sizing: border-box;
    gap: var(--sp-1);
    padding: 7px var(--sp-3);
    border-radius: var(--radius-l);
    background: var(--bg-subtle);
  }
  .mentioned .bubble {
    box-shadow: inset 3px 0 0 var(--accent);
  }
  .hit .bubble {
    outline: 2px solid var(--focus);
    outline-offset: 2px;
  }
  .own .bubble {
    background: var(--sel-bg);
    color: var(--on-accent);
  }
  .text {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }
  .bubble.placeholder,
  .bubble.failed,
  .bubble.big {
    border: 1px solid var(--line-strong);
    background: none;
    color: var(--text);
  }
  .bubble.placeholder .text,
  .bubble.emote .text {
    font-style: italic;
  }
  .bubble.notice {
    opacity: 0.85;
  }
  .bubble.big {
    border: none;
    padding: 0;
  }
  .big .text {
    font-size: 40px;
    line-height: 1.2;
  }
  .reply {
    display: grid;
    min-height: 0;
    padding: 0 0 0 var(--sp-2);
    border: none;
    border-left: 2px solid currentcolor;
    border-radius: 0;
    background: none;
    color: inherit;
    text-align: left;
    font-size: var(--fs-s);
    overflow-wrap: anywhere;
  }
  .meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0 var(--sp-2);
    font-size: var(--fs-xs);
    color: var(--text-2);
  }
  .warn {
    color: var(--warn);
  }
  .bad {
    justify-content: flex-end;
    color: var(--danger);
  }
  .link {
    min-height: 0;
    padding: 0;
    border: none;
    background: none;
    color: var(--link);
    font-size: inherit;
  }
  .day {
    display: grid;
    place-items: center;
    margin: var(--sp-4) 0 var(--sp-2);
  }
  .day span {
    padding: 2px var(--sp-3);
    border-radius: var(--radius-pill);
    background: var(--bg-subtle);
    font-size: var(--fs-xs);
    color: var(--text-2);
  }
  .info {
    margin: var(--sp-2) 0;
    font-size: var(--fs-xs);
    text-align: center;
    color: var(--text-2);
    overflow-wrap: anywhere;
  }
  .new {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    margin: var(--sp-3) 0 var(--sp-1);
    font-size: var(--fs-xs);
    font-weight: 600;
    color: var(--accent);
  }
  .new::before,
  .new::after {
    content: "";
    flex: 1;
    height: 1px;
    background: var(--accent);
  }
  .jump {
    position: absolute;
    top: calc(var(--titlebar-h) + var(--sp-2));
    left: 50%;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    border-radius: var(--radius-pill);
  }
  .down {
    position: absolute;
    right: var(--sp-5);
    bottom: 92px;
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    padding: 0;
    border-radius: 50%;
  }
  .error {
    margin: 0;
    padding: var(--sp-2) var(--sp-4);
  }
  .compose {
    position: relative;
    flex: none;
    display: grid;
    gap: var(--sp-1);
    padding: var(--sp-3) var(--sp-4);
    border-top: 1px solid var(--line);
  }
  .typing {
    display: flex;
    align-items: baseline;
    gap: var(--sp-1);
    white-space: nowrap;
    margin: 0;
    padding: 0 var(--sp-4);
    font-size: var(--fs-s);
    color: var(--text-2);
  }
  .writer {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /* Drei Punkte, die nacheinander aufsteigen; ohne Bewegung stehen sie still. */
  .dots {
    flex: none;
    display: inline-flex;
    gap: 3px;
  }
  .dots i {
    width: 4px;
    height: 4px;
    border-radius: 50%;
    background: currentColor;
  }
  @media (prefers-reduced-motion: no-preference) {
    .dots i {
      animation: tippen 1.2s ease-in-out infinite;
    }
    .dots i:nth-child(2) {
      animation-delay: 0.15s;
    }
    .dots i:nth-child(3) {
      animation-delay: 0.3s;
    }
  }
  @keyframes tippen {
    0%,
    60%,
    100% {
      opacity: 0.4;
      transform: none;
    }
    30% {
      opacity: 1;
      transform: translateY(-3px);
    }
  }
  .about {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-1) var(--sp-2);
    border-left: 2px solid var(--accent);
    font-size: var(--fs-s);
  }
  .about > span {
    flex: 1;
    display: grid;
    min-width: 0;
  }
  .line {
    overflow: hidden;
    color: var(--text-2);
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pop {
    position: absolute;
    right: var(--sp-4);
    bottom: calc(100% - var(--sp-1));
    z-index: 5;
  }
  .field {
    display: flex;
    align-items: flex-end;
    gap: var(--sp-1);
    padding: var(--sp-1);
    border: 1px solid var(--line-strong);
    border-radius: 20px;
    background: var(--bg-field);
  }
  .field:focus-within {
    outline: 2px solid var(--focus);
    outline-offset: -1px;
  }
  textarea {
    all: unset;
    flex: 1;
    box-sizing: border-box;
    min-width: 0;
    max-height: 160px;
    padding: var(--sp-1) 0;
    overflow-y: auto;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    font-size: var(--fs-base);
    line-height: 20px;
  }
  .send {
    flex: none;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: none;
    border-radius: 50%;
    background: var(--sel-bg);
    color: var(--on-accent);
  }
  .send:disabled {
    background: var(--bg-subtle);
    color: var(--text-2);
  }
  .compose .hint {
    font-size: var(--fs-xs);
  }
  .invite {
    flex: 1;
    display: grid;
    align-content: center;
    justify-items: center;
    gap: var(--sp-3);
    padding: var(--sp-5);
    text-align: center;
    overflow-wrap: anywhere;
  }
  .invite p,
  h3 {
    margin: 0;
  }
  .btns {
    display: flex;
    gap: var(--sp-2);
  }
</style>
