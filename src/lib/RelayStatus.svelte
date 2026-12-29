<script lang="ts">
  // Fußzeile: Zustand des WSS-Tunnels, immer sichtbar. Grün verbunden, rot
  // getrennt; der Text nennt den Zustand zusätzlich (nicht nur Farbe).
  // Getrennt heißt: keine Verbindungen, auch keine direkten.
  import { onMount } from "svelte";
  import * as api from "./api";
  import StatusDot from "./StatusDot.svelte";

  // Auf dem Sperrbildschirm (`locked`): nur mit Relay und ohne Angaben zur
  // Ursache, sie könnten die Adresse nennen.
  let { locked = false }: { locked?: boolean } = $props();

  let status = $state<api.RelayStatus | null>(null);

  const LABEL: Record<api.RelayState, string> = {
    off: "Ohne Relay",
    unknown: "Relay wird geprüft",
    connected: "Relay verbunden",
    disconnected: "Relay getrennt",
  };
  const TONE = { off: "neutral", unknown: "neutral", connected: "ok", disconnected: "bad" } as const;

  const title = $derived.by(() => {
    if (!status) return "";
    switch (status.state) {
      case "off":
        return "Kein Relay eingestellt: Verbindungen gehen direkt zum Server.";
      case "unknown":
        return "Der Relay wird geprüft.";
      case "connected":
        return "Alle Verbindungen laufen über den Relay.";
      case "disconnected":
        return `${status.error ?? "Relay nicht erreichbar."} Ohne Relay wird nicht direkt verbunden.`;
    }
  });

  onMount(() => {
    let stop: (() => void) | undefined;
    let gone = false;
    api
      .relayStatus()
      .then((s) => (status = s))
      .catch(() => {});
    api
      .onRelayStatus((s) => (status = s))
      .then((f) => (gone ? f() : (stop = f)))
      .catch(() => {});
    return () => {
      gone = true;
      stop?.();
    };
  });
</script>

{#if locked}
  {#if status && status.state !== "off"}
    <span class="relay" role="status" data-testid="relay-status"><StatusDot tone={TONE[status.state]} text={LABEL[status.state]} /></span>
  {/if}
{:else if status}
  <span class="relay {status.state}" role="status" title={title} data-testid="relay-status">
    <StatusDot tone={TONE[status.state]} text={LABEL[status.state]} />
  </span>
{:else}
  <span class="relay"></span>
{/if}

<style>
  .relay {
    flex: 1;
    min-width: 0;
    display: inline-flex;
    align-items: center;
    gap: var(--sp-2);
  }
</style>
