import { invoke } from "@tauri-apps/api/core";

// In-memory cache for thumbnails on the frontend side
const thumbnailMemoryCache = new Map<string, string>();

interface QueueTask {
  path: string;
  resolve: (base64: string) => void;
  reject: (err: any) => void;
  cancelled: boolean;
}

const MAX_CONCURRENT = 6;
let runningCount = 0;
const queue: QueueTask[] = [];

function processNext() {
  if (runningCount >= MAX_CONCURRENT || queue.length === 0) {
    return;
  }

  const task = queue.shift();
  if (!task) return;

  if (task.cancelled) {
    processNext();
    return;
  }

  // Double check memory cache before invoking
  if (thumbnailMemoryCache.has(task.path)) {
    task.resolve(thumbnailMemoryCache.get(task.path)!);
    processNext();
    return;
  }

  runningCount++;
  invoke<string>("get_thumbnail_base64", { path: task.path })
    .then((result) => {
      thumbnailMemoryCache.set(task.path, result);
      if (!task.cancelled) {
        task.resolve(result);
      }
    })
    .catch((err) => {
      if (!task.cancelled) {
        task.reject(err);
      }
    })
    .finally(() => {
      runningCount--;
      processNext();
    });
}

/**
 * Request thumbnail with concurrency control and cancellation support.
 */
export function requestThumbnail(
  path: string,
  onResult: (base64: string) => void,
  onError: (err: any) => void
): () => void {
  // Check memory cache first
  if (thumbnailMemoryCache.has(path)) {
    onResult(thumbnailMemoryCache.get(path)!);
    return () => {};
  }

  const task: QueueTask = {
    path,
    resolve: onResult,
    reject: onError,
    cancelled: false,
  };

  // Push to queue and trigger process
  queue.push(task);
  processNext();

  // Return cancel function
  return () => {
    task.cancelled = true;
    const idx = queue.indexOf(task);
    if (idx !== -1) {
      queue.splice(idx, 1);
    }
  };
}

/**
 * Clear queue when switching directory to avoid backlog
 */
export function clearThumbnailQueue() {
  for (const task of queue) {
    task.cancelled = true;
  }
  queue.length = 0;
}
