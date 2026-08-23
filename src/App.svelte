<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import TreeNode from "./lib/TreeNode.svelte";
  import ThumbnailGrid from "./lib/ThumbnailGrid.svelte";
  import PreviewPane from "./lib/PreviewPane.svelte";

  let windowWidth = 1024;
  let leftPaneWidth = 220;
  let rightPaneWidth = 300;

  const MIN_LEFT = 150;
  const MIN_RIGHT = 180;
  const MIN_CENTER = 200;

  let isDraggingLeft = false;
  let isDraggingRight = false;

  let drives: { name: string; path: string; is_dir: boolean }[] = [];
  let driveError = "";
  
  let selectedFolderPath = "";
  let selectedImagePath = "";

  // Automatically clamp pane widths whenever window is resized
  $: if (windowWidth) {
    const available = windowWidth - 8; // account for resizers (4px * 2)
    if (leftPaneWidth + rightPaneWidth + MIN_CENTER > available) {
      // Proportionally or safely shrink panes to fit
      const excess = (leftPaneWidth + rightPaneWidth + MIN_CENTER) - available;
      // Shrink right first, then left
      rightPaneWidth = Math.max(MIN_RIGHT, rightPaneWidth - excess);
      const remainingExcess = (leftPaneWidth + rightPaneWidth + MIN_CENTER) - available;
      if (remainingExcess > 0) {
        leftPaneWidth = Math.max(MIN_LEFT, leftPaneWidth - remainingExcess);
      }
    }
  }

  onMount(async () => {
    try {
      drives = await invoke("get_drives");
    } catch (e) {
      driveError = String(e);
      console.error(e);
    }
  });

  function onMouseMove(e: MouseEvent) {
    if (isDraggingLeft) {
      const maxLeft = Math.max(MIN_LEFT, windowWidth - rightPaneWidth - MIN_CENTER - 8);
      leftPaneWidth = Math.max(MIN_LEFT, Math.min(e.clientX, maxLeft));
    } else if (isDraggingRight) {
      const maxRight = Math.max(MIN_RIGHT, windowWidth - leftPaneWidth - MIN_CENTER - 8);
      rightPaneWidth = Math.max(MIN_RIGHT, Math.min(windowWidth - e.clientX, maxRight));
    }
  }

  function onMouseUp() {
    isDraggingLeft = false;
    isDraggingRight = false;
  }

  function handleFolderSelect(event: CustomEvent<{ path: string }>) {
    selectedFolderPath = event.detail.path;
    selectedImagePath = ""; // Clear preview when changing folders
  }

  function handleImageSelect(event: CustomEvent<{ path: string }>) {
    selectedImagePath = event.detail.path;
  }
</script>

<svelte:window bind:innerWidth={windowWidth} on:mousemove={onMouseMove} on:mouseup={onMouseUp} />

<main>
  <div class="layout">
    <div class="pane left-pane" style="width: {leftPaneWidth}px">
      <div class="pane-header">Folders</div>
      <div class="pane-content">
        {#if driveError}
          <div class="error">{driveError}</div>
        {/if}
        {#each drives as drive}
          <TreeNode 
            name={drive.name} 
            path={drive.path} 
            isDir={drive.is_dir} 
            on:select={handleFolderSelect} 
          />
        {/each}
      </div>
    </div>
    
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="resizer" on:mousedown={() => isDraggingLeft = true}></div>

    <div class="pane center-pane">
      <div class="pane-header">Thumbnails</div>
      <div class="pane-content" style="padding: 0;"> <!-- Remove padding for exact grid sizing -->
        {#if selectedFolderPath}
          <ThumbnailGrid 
            path={selectedFolderPath} 
            on:select={handleImageSelect} 
          />
        {:else}
          <p class="placeholder">Select a folder from the left pane to view images.</p>
        {/if}
      </div>
    </div>

    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="resizer" on:mousedown={() => isDraggingRight = true}></div>

    <div class="pane right-pane" style="width: {rightPaneWidth}px">
      <div class="pane-header">Preview & Info</div>
      <div class="pane-content" style="padding: 0;">
        <PreviewPane selectedImagePath={selectedImagePath} />
      </div>
    </div>
  </div>
</main>

<style>
  :global(body) {
    background: #1e1e1e;
    color: #ffffff;
  }

  main {
    width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .layout {
    display: flex;
    flex: 1;
    width: 100%;
    height: 100%;
    overflow: hidden;
    background: rgba(30, 30, 30, 0.85); 
  }

  /* Global light mode override for the pane background */
  @media (prefers-color-scheme: light) {
    :global(body) {
      background: #f5f5f5;
      color: #1a1a1a;
    }
    .layout {
      background: rgba(245, 245, 245, 0.85);
    }
  }

  .pane {
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .left-pane {
    flex-shrink: 0;
    min-width: 150px;
  }

  .center-pane {
    flex: 1;
    min-width: 0;
  }

  .right-pane {
    flex-shrink: 0;
    min-width: 180px;
  }

  .pane-header {
    padding: 8px 12px;
    font-size: 0.85em;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    background: rgba(0, 0, 0, 0.2);
    border-bottom: 1px solid rgba(255, 255, 255, 0.1);
    user-select: none;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  @media (prefers-color-scheme: light) {
    .pane-header {
      background: rgba(0, 0, 0, 0.05);
      border-bottom: 1px solid rgba(0, 0, 0, 0.1);
    }
  }

  .pane-content {
    flex: 1;
    overflow: auto;
    padding: 8px;
  }

  /* Simple styling for the resizers between panes */
  .resizer {
    width: 4px;
    flex-shrink: 0;
    background: rgba(128, 128, 128, 0.2);
    cursor: col-resize;
    transition: background 0.2s;
  }
  
  .resizer:hover, .resizer:active {
    background: #0078d4; /* Windows accent color */
  }

  .placeholder {
    color: #888;
    text-align: center;
    margin-top: 2rem;
    font-style: italic;
  }
</style>
