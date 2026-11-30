// Controls the full-screen Equalizer editor overlay — mounted at the top level
// (+page.svelte) alongside the other whole-screen modes (mini player, full-screen
// player), replacing Sidebar + MainView + PlayerBar entirely rather than living
// inside Settings' MainView subtree.
import { writable } from 'svelte/store';

export const isEqEditorOpen = writable(false);

export function openEqEditor(): void {
    isEqEditorOpen.set(true);
}

export function closeEqEditor(): void {
    isEqEditorOpen.set(false);
}