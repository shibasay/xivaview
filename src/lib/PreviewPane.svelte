<script lang="ts">
  import { invoke, convertFileSrc } from "@tauri-apps/api/core";

  export let selectedImagePath: string = "";

  type ImageInfo = {
    path: string;
    exif_data: Record<string, string>;
  };

  let info: ImageInfo | null = null;
  let loading = false;
  let errorStr = "";
  let currentSrc = "";
  let imageError = false;

  $: if (selectedImagePath) {
    currentSrc = convertFileSrc(selectedImagePath);
    imageError = false;
    loadImageInfo();
  } else {
    currentSrc = "";
    info = null;
  }

  async function handleImageError() {
    // If convertFileSrc failed (e.g. protocol restriction), fallback to raw base64
    if (selectedImagePath && !currentSrc.startsWith("data:")) {
      try {
        currentSrc = await invoke<string>("get_raw_image_base64", { path: selectedImagePath });
      } catch (e) {
        console.error("Failed to load raw image fallback:", e);
        imageError = true;
      }
    } else {
      imageError = true;
    }
  }

  async function loadImageInfo() {
    loading = true;
    errorStr = "";
    info = null;

    try {
      info = await invoke("get_image_info", { path: selectedImagePath });
    } catch (e) {
      errorStr = String(e);
      console.error("Failed to load image info:", e);
    } finally {
      loading = false;
    }
  }

  // Helper to format EXIF data nicely
  function formatExif(exif: Record<string, string>) {
    return Object.entries(exif)
      .sort(([keyA], [keyB]) => keyA.localeCompare(keyB))
      .map(([key, value]) => ({ key, value }));
  }
</script>

<div class="preview-container">
  {#if !selectedImagePath}
    <div class="message">Select an image to view details.</div>
  {:else}
    <div class="image-wrapper">
      {#if currentSrc && !imageError}
        <img src={currentSrc} alt="Preview" on:error={handleImageError} />
      {:else}
        <div class="no-preview">No preview available</div>
      {/if}
    </div>
    
    <div class="exif-wrapper">
      <h3>Metadata</h3>
      {#if loading}
        <div class="message">Loading info...</div>
      {:else if errorStr}
        <div class="message error">{errorStr}</div>
      {:else if info}
        <div class="exif-grid">
          <div class="exif-row">
            <span class="exif-key">Path</span>
            <span class="exif-value path-value" title={info.path}>{info.path}</span>
          </div>
          {#each formatExif(info.exif_data) as { key, value }}
            <div class="exif-row">
              <span class="exif-key">{key}</span>
              <span class="exif-value" title={value}>{value}</span>
            </div>
          {/each}
          {#if Object.keys(info.exif_data).length === 0}
            <div class="message">No EXIF data found.</div>
          {/if}
        </div>
      {/if}
    </div>
  {/if}
</div>

<style>
  .preview-container {
    display: flex;
    flex-direction: column;
    height: 100%;
    overflow: hidden;
  }

  .message {
    padding: 2em;
    text-align: center;
    color: #888;
  }
  
  .error {
    color: #ff6b6b;
  }

  .image-wrapper {
    flex: 0 0 50%;
    display: flex;
    align-items: center;
    justify-content: center;
    background: rgba(0, 0, 0, 0.2);
    border-bottom: 1px solid rgba(255, 255, 255, 0.1);
    overflow: hidden;
    padding: 8px;
  }

  @media (prefers-color-scheme: light) {
    .image-wrapper {
      background: rgba(0, 0, 0, 0.05);
      border-bottom: 1px solid rgba(0, 0, 0, 0.1);
    }
  }

  .image-wrapper img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
    box-shadow: 0 4px 8px rgba(0,0,0,0.3);
  }

  .no-preview {
    color: #666;
    font-style: italic;
  }

  .exif-wrapper {
    flex: 1;
    overflow-y: auto;
    padding: 12px;
  }

  .exif-wrapper h3 {
    margin-top: 0;
    margin-bottom: 12px;
    font-size: 0.9em;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: #aaa;
    border-bottom: 1px solid rgba(255, 255, 255, 0.1);
    padding-bottom: 4px;
  }

  @media (prefers-color-scheme: light) {
    .exif-wrapper h3 {
      color: #555;
      border-bottom: 1px solid rgba(0, 0, 0, 0.1);
    }
  }

  .exif-grid {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .exif-row {
    display: flex;
    font-size: 0.8em;
    padding: 2px 0;
    border-bottom: 1px dotted rgba(255, 255, 255, 0.05);
  }

  @media (prefers-color-scheme: light) {
    .exif-row {
      border-bottom: 1px dotted rgba(0, 0, 0, 0.05);
    }
  }

  .exif-key {
    flex: 0 0 120px;
    font-weight: 600;
    color: #999;
  }

  @media (prefers-color-scheme: light) {
    .exif-key {
      color: #666;
    }
  }

  .exif-value {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .path-value {
    direction: rtl;
    text-align: left;
  }
</style>
