<script lang="ts">
  import { onMount, onDestroy, createEventDispatcher } from "svelte";
  import { requestThumbnail } from "./thumbnailQueue";

  export let img: { name: string; path: string; thumbnail_base64?: string };
  
  const dispatch = createEventDispatcher();
  
  let base64 = img.thumbnail_base64 || "";
  let loading = !base64;
  let error = false;
  let cancelFn: (() => void) | null = null;

  onMount(() => {
    if (!base64) {
      cancelFn = requestThumbnail(
        img.path,
        (result) => {
          base64 = result;
          loading = false;
        },
        (err) => {
          console.error("Failed to load thumbnail for", img.path, err);
          error = true;
          loading = false;
        }
      );
    }
  });

  onDestroy(() => {
    if (cancelFn) {
      cancelFn();
    }
  });

  function handleClick() {
    dispatch("select", { path: img.path });
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="thumbnail-item" on:click={handleClick}>
  {#if base64}
    <img src={base64} alt={img.name} loading="lazy" />
  {:else if loading}
    <div class="no-thumb loading">⌛</div>
  {:else if error}
    <div class="no-thumb error">⚠️</div>
  {:else}
    <div class="no-thumb">🖼️</div>
  {/if}
  <div class="title" title={img.name}>{img.name}</div>
</div>

<style>
  .thumbnail-item {
    width: 150px;
    height: 150px;
    display: flex;
    flex-direction: column;
    align-items: center;
    background: rgba(0, 0, 0, 0.2);
    border-radius: 6px;
    overflow: hidden;
    cursor: pointer;
    transition: transform 0.1s, background 0.1s;
    user-select: none;
    box-sizing: border-box;
    /* Optional: glassmorphism border */
    border: 1px solid rgba(255, 255, 255, 0.05);
  }

  @media (prefers-color-scheme: light) {
    .thumbnail-item {
      background: rgba(0, 0, 0, 0.05);
      border: 1px solid rgba(0, 0, 0, 0.05);
    }
  }

  .thumbnail-item:hover {
    transform: scale(1.02);
    background: rgba(0, 120, 212, 0.3); /* Windows accent hint */
  }

  .thumbnail-item img {
    width: 100%;
    height: 120px;
    object-fit: cover;
  }

  .no-thumb {
    width: 100%;
    height: 120px;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 2em;
    background: rgba(0, 0, 0, 0.1);
  }

  @media (prefers-color-scheme: light) {
    .no-thumb {
      background: rgba(255, 255, 255, 0.5);
    }
  }
  
  .loading {
    opacity: 0.5;
    animation: pulse 1.5s infinite;
  }
  
  @keyframes pulse {
    0% { transform: scale(0.95); opacity: 0.5; }
    50% { transform: scale(1.05); opacity: 0.8; }
    100% { transform: scale(0.95); opacity: 0.5; }
  }

  .title {
    width: 100%;
    height: 30px;
    padding: 0 6px;
    font-size: 0.8em;
    line-height: 30px;
    text-align: center;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    box-sizing: border-box;
  }
</style>
