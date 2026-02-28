<script lang="ts">
  import { onMount } from "svelte";
  import { invoke, convertFileSrc } from "@tauri-apps/api/core";
  import { createVirtualizer } from '@tanstack/svelte-virtual';

  export let path: string;
  import { createEventDispatcher } from 'svelte';
  const dispatch = createEventDispatcher();

  let images: { name: string; path: string; thumbnail_base64?: string }[] = [];
  let loading = false;
  let errorStr = "";

  // The scrolling container element
  let virtualListEl: HTMLDivElement;

  // We want a grid. TanStack Virtual works best with lists.
  // To make a grid, we calculate how many columns fit in the container,
  // then divide the total items into rows.
  let containerWidth = 0;
  let columnWidth = 150; // Thumbnail size + padding
  $: columns = Math.max(1, Math.floor(containerWidth / columnWidth));
  $: rows = Math.ceil(images.length / columns);

  // Re-fetch images when the selected path changes
  $: if (path) {
    loadImages();
  }

  async function loadImages() {
    if (!path) return;
    loading = true;
    errorStr = "";
    images = [];
    try {
      images = await invoke("get_images", { path });
    } catch (e) {
      errorStr = String(e);
      console.error(e);
    } finally {
      loading = false;
    }
  }

  $: virtualizer = createVirtualizer({
    count: rows,
    getScrollElement: () => virtualListEl,
    estimateSize: () => 150, // Row height
    overscan: 2,
  });

  function selectImage(imgPath: string) {
    dispatch('select', { path: imgPath });
  }

  // Handle ResizeObserver for dynamic column counts
  onMount(() => {
    if (virtualListEl) {
      const resizeObserver = new ResizeObserver(entries => {
        for (let entry of entries) {
           containerWidth = entry.contentRect.width;
        }
      });
      resizeObserver.observe(virtualListEl);
      return () => resizeObserver.disconnect();
    }
  });

</script>

<div class="grid-container" bind:this={virtualListEl}>
  {#if loading}
    <div class="message">Loading images...</div>
  {:else if errorStr}
    <div class="message error">{errorStr}</div>
  {:else if images.length === 0}
    <div class="message">No images found in this folder.</div>
  {:else}
    <div 
      style="height: {$virtualizer.getTotalSize()}px; width: 100%; position: relative;"
    >
      {#each $virtualizer.getVirtualItems() as row}
        <div
          class="row"
          style="
            position: absolute;
            top: 0;
            left: 0;
            width: 100%;
            height: {row.size}px;
            transform: translateY({row.start}px);
            display: flex;
            gap: 8px;
            padding: 0 8px;
          "
        >
          <!-- Derive the items for this specific row based on column count -->
          {#each Array.from({ length: columns }) as _, colIndex}
            {@const itemIndex = row.index * columns + colIndex}
            {#if itemIndex < images.length}
              {@const img = images[itemIndex]}
              <!-- svelte-ignore a11y_click_events_have_key_events -->
              <!-- svelte-ignore a11y_no_static_element_interactions -->
              <div class="thumbnail-item" on:click={() => selectImage(img.path)}>
                {#if img.thumbnail_base64}
                  <img src={img.thumbnail_base64} alt={img.name} loading="lazy" />
                {:else}
                  <div class="no-thumb">🖼️</div>
                {/if}
                <div class="title" title={img.name}>{img.name}</div>
              </div>
            {/if}
          {/each}
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .grid-container {
    height: 100%;
    width: 100%;
    overflow-y: auto;
    overflow-x: hidden;
  }

  .message {
    padding: 2em;
    text-align: center;
    color: #888;
  }
  
  .error {
    color: #ff6b6b;
  }

  .thumbnail-item {
    width: 142px; /* columnWidth (150) - gap (8) */
    height: 142px;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding: 4px;
    border-radius: 6px;
    cursor: pointer;
    transition: background 0.1s;
  }

  .thumbnail-item:hover {
    background: rgba(255, 255, 255, 0.1);
  }

  @media (prefers-color-scheme: light) {
    .thumbnail-item:hover {
      background: rgba(0, 0, 0, 0.05);
    }
  }

  .thumbnail-item img {
    max-width: 120px;
    max-height: 100px;
    object-fit: contain;
    margin-bottom: 4px;
    /* subtle shadow for images to lift them off the background */
    box-shadow: 0 2px 4px rgba(0,0,0,0.2);
  }

  .title {
    width: 100%;
    font-size: 0.75em;
    text-align: center;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
