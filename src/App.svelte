<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import TreeNode from "./lib/TreeNode.svelte";
  import ThumbnailGrid from "./lib/ThumbnailGrid.svelte";
  import PreviewPane from "./lib/PreviewPane.svelte";

  let leftPaneWidth = 250;
  let rightPaneWidth = 300;

  let isDraggingLeft = false;
  let isDraggingRight = false;

  let drives: { name: string; path: string; is_dir: boolean }[] = [];
  let driveError = "";
  
  let selectedFolderPath = "";
  let selectedImagePath = "";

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
      leftPaneWidth = Math.max(150, Math.min(e.clientX, window.innerWidth - rightPaneWidth - 100));
    } else if (isDraggingRight) {
      rightPaneWidth = Math.max(200, Math.min(window.innerWidth - e.clientX, window.innerWidth - leftPaneWidth - 100));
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

<svelte:window on:mousemove={onMouseMove} on:mouseup={onMouseUp} />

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
    <div class="resizer" on:mousedown={() => isDraggingLeft = true} />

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
    <div class="resizer" on:mousedown={() => isDraggingRight = true} />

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
    margin: 0;
    padding: 0;
    overflow: hidden;
    /* Make the whole app background transparent to show Mica */
    background: transparent;
  }

  main {
    width: 100vw;
    height: 100vh;
    display: flex;
    flex-direction: column;
  }

  .layout {
    display: flex;
    flex: 1;
    height: 100%;
    /* Slight semi-transparent background to make text readable over Mica */
    background: rgba(30, 30, 30, 0.4); 
  }

  /* Global light mode override for the pane background */
  @media (prefers-color-scheme: light) {
    .layout {
      background: rgba(255, 255, 255, 0.4);
    }
  }

  .pane {
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .left-pane {
    width: 250px;
    min-width: 150px;
  }

  .center-pane {
    flex: 1;
    min-width: 300px;
  }

  .right-pane {
    width: 300px;
    min-width: 200px;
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
