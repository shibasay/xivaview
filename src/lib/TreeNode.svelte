<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { createEventDispatcher } from 'svelte';

  export let name: string;
  export let path: string;
  export let isDir: boolean;

  const dispatch = createEventDispatcher();

  let expanded = false;
  let children: { name: string; path: string; is_dir: boolean }[] = [];
  let loading = false;
  let hasLoaded = false;

  async function toggle() {
    if (!isDir) return;

    expanded = !expanded;

    // Load children lazily on first expand
    if (expanded && !hasLoaded) {
      loading = true;
      try {
        children = await invoke("read_dir", { path });
        hasLoaded = true;
      } catch (err) {
        console.error("Failed to read dir:", err);
      } finally {
        loading = false;
      }
    }
  }

  function select() {
    if (isDir) {
        dispatch('select', { path });
    }
  }
</script>

<div class="node">
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="node-content" class:expanded on:click={select}>
    {#if isDir}
      <button class="expander" on:click|stopPropagation={toggle}>
        {expanded ? "▼" : "▶"}
      </button>
      <span class="icon">📁</span>
    {:else}
      <span class="expander-placeholder"></span>
      <span class="icon">📄</span>
    {/if}
    <span class="name">{name}</span>
  </div>

  {#if expanded && isDir}
    <div class="children">
      {#if loading}
        <div class="loading">Loading...</div>
      {:else if children.length === 0}
        <div class="empty">(Empty)</div>
      {:else}
        {#each children as child}
          <svelte:self 
            name={child.name} 
            path={child.path} 
            isDir={child.is_dir} 
            on:select 
          />
        {/each}
      {/if}
    </div>
  {/if}
</div>

<style>
  .node {
    user-select: none;
  }

  .node-content {
    display: flex;
    align-items: center;
    padding: 2px 4px;
    cursor: pointer;
    border-radius: 4px;
    white-space: nowrap;
  }

  .node-content:hover {
    background: rgba(255, 255, 255, 0.1);
  }

  /* Light mode hover override */
  @media (prefers-color-scheme: light) {
    .node-content:hover {
      background: rgba(0, 0, 0, 0.05);
    }
  }

  .expander {
    background: none;
    border: none;
    color: inherit;
    font-size: 0.8em;
    width: 20px;
    height: 20px;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    margin-right: 4px;
    cursor: pointer;
    opacity: 0.7;
  }

  .expander:hover {
    opacity: 1;
    background: rgba(128, 128, 128, 0.3);
    border-radius: 4px;
  }

  .expander-placeholder {
    width: 24px;
  }

  .icon {
    margin-right: 6px;
    font-size: 1.1em;
  }

  .name {
    font-size: 0.9em;
  }

  .children {
    padding-left: 20px;
  }

  .loading, .empty {
    padding: 4px 24px;
    font-size: 0.8em;
    color: #888;
    font-style: italic;
  }
</style>
