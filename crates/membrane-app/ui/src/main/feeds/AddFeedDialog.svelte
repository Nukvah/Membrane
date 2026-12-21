<!-- Add feed, DESIGN MOCKUP: paste an address, Membrane fetches it once and shows what it
     found (name, items, whether they carry magnet links), then a name, how often, and an
     optional "download everything new" that makes a rule for this feed. -->
<script lang="ts">
  import { Icon, PillButton, Toggle } from "../../lib/controls";
  import Dialog from "../menus/Dialog.svelte";
</script>

<Dialog
  icon="rss"
  title="Add a feed"
  text="Paste the address of an RSS or Atom feed. Membrane reads it once now to show what it holds."
  width={560}
  enterLabel="add"
>
  <label class="field">
    <Icon name="link" size={16} />
    <input value="https://releases.moonforge.example/rss" spellcheck="false" />
  </label>

  <div class="found">
    <span class="mono">M</span>
    <div class="ft">
      <b>Moonforge Releases</b>
      <small>48 items · newest 12 min ago · magnet links with sizes</small>
    </div>
    <span class="ok"><Icon name="check" size={13} weight={2.4} />Looks good</span>
  </div>

  <div class="rows">
    <div class="r">
      <span class="l">Name</span>
      <label class="mini"><input value="Moonforge Releases" /></label>
    </div>
    <div class="r">
      <span class="l">Check every<small>The feed asks for 30 min at least</small></span>
      <span class="choice">
        <button disabled title="The feed asks for 30 min at least">15 min</button><button class="on">30 min</button><button>1 h</button><button>6 h</button>
      </span>
    </div>
    <div class="r">
      <span class="l">Download everything new<small>Makes a rule for this feed; what's there now is left alone</small></span>
      <Toggle on={false} label="Download everything new" />
    </div>
  </div>

  {#snippet buttons()}
    <PillButton icon="close" label="Cancel" />
    <PillButton icon="plus" label="Add feed" accent />
  {/snippet}
</Dialog>

<style>
  .field {
    display: flex; align-items: center; gap: 8px; height: 38px; margin: 16px 0 0; padding: 0 12px;
    border-radius: 9px; background: var(--field); box-shadow: inset 0 0 0 1.5px var(--accent); color: var(--ink-faint);
  }
  input { flex: 1; min-width: 0; border: 0; outline: 0; background: none; color: var(--ink); font-weight: 400; }
  .found { display: flex; align-items: center; gap: 12px; margin-top: 12px; padding: 10px 12px; border-radius: 10px; background: var(--surface); box-shadow: inset 0 0 0 1px var(--line); }
  .mono { display: grid; place-items: center; width: 32px; height: 32px; border-radius: 9px; background: color-mix(in srgb, hsl(222 62% 46%) 14%, var(--surface)); color: hsl(222 62% 46%); font-size: 15px; font-weight: 600; }
  .ft { display: flex; flex: 1; flex-direction: column; gap: 2px; min-width: 0; }
  .ft b { font-weight: 500; }
  .ft small { color: var(--ink-faint); font-size: 12px; }
  .ok { display: inline-flex; align-items: center; gap: 4px; height: 22px; padding: 0 9px 0 7px; border-radius: 11px; background: var(--pill-ok); color: var(--up); font-size: 11.5px; font-weight: 500; }
  .rows { margin-top: 8px; }
  .r { display: flex; align-items: center; gap: 14px; min-height: 50px; border-bottom: 1px solid var(--line-soft); }
  .r:last-child { border-bottom: 0; }
  .l { display: flex; flex: 1; flex-direction: column; gap: 2px; font-weight: 500; }
  .l small { color: var(--ink-faint); font-size: 12px; font-weight: 300; }
  .mini { display: flex; width: 240px; height: 32px; padding: 0 10px; border: 1px solid var(--line); border-radius: 8px; background: var(--surface); }
  .choice { display: inline-flex; height: 32px; padding: 2px; border-radius: 8px; background: var(--field); }
  .choice button { padding: 0 11px; border: 1px solid transparent; border-radius: 6px; background: none; color: var(--ink-dim); font-size: 12.5px; font-weight: 400; }
  .choice button:disabled { opacity: 0.4; }
  .choice button.on { border-color: var(--line); background: var(--surface); color: var(--ink); font-weight: 500; }
</style>
