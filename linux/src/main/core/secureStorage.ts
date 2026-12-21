import { safeStorage } from 'electron';

/** Never accept Electron's Linux plaintext-key fallback. */
export function secureStorageAvailable(): boolean {
  try {
    if (!safeStorage.isEncryptionAvailable()) return false;
    if (process.platform !== 'linux') return true;
    const backend = safeStorage.getSelectedStorageBackend();
    return backend !== 'basic_text' && backend !== 'unknown';
  } catch { return false; }
}
