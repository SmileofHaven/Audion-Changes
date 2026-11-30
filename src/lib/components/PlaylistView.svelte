<script lang="ts">
    import { playlists, loadPlaylists } from "$lib/stores/library";
    import { goToPlaylistDetail } from "$lib/stores/view";
    import type { Playlist } from "$lib/api/tauri";
    import {
        createPlaylist,
        getPlaylistTracks,
        deletePlaylist,
        renamePlaylist,
        beginFolderImport,
        pickFolder,
        pickFile,
        importPlaylistZip,
        importPlaylistM3u,
        importPlaylistFolder,
        exportPlaylistZip,
        exportPlaylistM3u,
        exportPlaylistFolder,
    } from "$lib/api/tauri";
    import { addToast } from "$lib/stores/toast";
    import { playlistCovers } from "$lib/stores/playlistCovers";
    import { contextMenu } from "$lib/stores/ui";
    import { buildPlaylistContextMenu } from "$lib/menus/contextMenus";
    import { confirm } from "$lib/stores/dialogs";
    import { _ } from "svelte-i18n";
    import {
        playTracks,
        addToQueue,
        currentPlaylistId,
        isPlaying,
        togglePlay,
    } from "$lib/stores/player";
    import type { Writable } from "svelte/store";
    import {
        pinnedItems,
        isPinned,
    } from "$lib/stores/pinned";
    import VirtualizedGrid from "./Virtualizedgrid.svelte";
    import MediaCard from "./MediaCard.svelte";
    import { onDestroy } from "svelte";
    import { saveScroll, getScroll } from "$lib/stores/scrollMemory";
    import { progressiveScan } from "$lib/stores/progressiveScan"

    let currentScrollTop = getScroll("playlists");

    onDestroy(() => {
        saveScroll("playlists", currentScrollTop);
    });


    // playlistCovers
    const typedPlaylistCovers: Writable<Record<string, string>> =
        playlistCovers;

    // Playback state
    $: playingPlaylistId = $currentPlaylistId;
    $: playing = $isPlaying;
    $: pausedPlaylistId = !playing ? playingPlaylistId : null;

    async function handlePlayPlaylist(id: number) {
        if (pausedPlaylistId === id) {
            togglePlay();
            return;
        }
        if (playingPlaylistId === id && playing) return;
        try {
            const tracks = await getPlaylistTracks(id);
            if (tracks.length > 0) {
                const playlist = $playlists.find((p) => p.id === id);
                playTracks(tracks, 0, {
                    type: "playlist",
                    playlistId: id,
                    displayName: playlist?.name ?? "Playlist",
                });
            }
        } catch (err) {
            console.error("Failed to play playlist:", err);
        }
    }

    async function handleAddToQueue(id: number) {
        try {
            const tracks = await getPlaylistTracks(id);
            if (tracks.length > 0) addToQueue(tracks);
        } catch (err) {
            console.error("Failed to add playlist to queue:", err);
        }
    }

    async function handleDeletePlaylist(id: number, name: string) {
        if (
            !(await confirm(`Delete playlist "${name}"?`, {
                title: "Delete Playlist",
                confirmLabel: "Delete",
                danger: true,
            }))
        )
            return;
        try {
            await deletePlaylist(id);
            await loadPlaylists();
        } catch (err) {
            console.error("Failed to delete playlist:", err);
        }
    }

    // Rename
    let renamingPlaylist: Playlist | null = null;
    let renameValue = "";
    let isRenaming = false;

    function startRename(playlist: Playlist) {
        renamingPlaylist = playlist;
        renameValue = playlist.name;
    }

    function cancelRename() {
        renamingPlaylist = null;
        renameValue = "";
    }

    async function commitRename() {
        if (!renamingPlaylist || !renameValue.trim()) return;
        if (renameValue.trim() === renamingPlaylist.name) {
            cancelRename();
            return;
        }
        isRenaming = true;
        try {
            await renamePlaylist(renamingPlaylist.id, renameValue.trim());
            await loadPlaylists();
            cancelRename();
        } catch (err) {
            console.error("Failed to rename playlist:", err);
        } finally {
            isRenaming = false;
        }
    }

    function handleRenameKeyDown(e: KeyboardEvent) {
        if (e.key === "Enter") commitRename();
        else if (e.key === "Escape") cancelRename();
    }

    // Navigation
    function handlePlaylistClick(playlist: Playlist, e: MouseEvent) {
        if ((e.target as HTMLElement).closest("[data-mediacard-play]")) return;
        goToPlaylistDetail(playlist.id, playlist.name);
    }

    function handlePlaylistContextMenu(playlist: Playlist, e: MouseEvent) {
        contextMenu.set({
            visible: true,
            x: e.clientX,
            y: e.clientY,
            items: buildPlaylistContextMenu({
                playlist,
                variant: "grid",
                onPlay: () => handlePlayPlaylist(playlist.id),
                onAddToQueue: () => handleAddToQueue(playlist.id),
                onRename: () => startRename(playlist),
                onDelete: () => handleDeletePlaylist(playlist.id, playlist.name),
                onExportZip: () => handleExportZip(playlist),
                onExportM3u: () => handleExportM3u(playlist),
                onExportFolder: () => handleExportFolder(playlist),
                t: $_,
            }),
        });
    }

    async function handleExportZip(playlist: Playlist) {
        try {
            addToast("Exporting…", "info");
            const result = await exportPlaylistZip(playlist.id, playlist.name);
            if (!result) return; // user cancelled
            const exported = result.track_count - result.skipped_count;
            const skippedMsg = result.skipped_count > 0
                ? ` (${result.skipped_count} streaming-only track${result.skipped_count === 1 ? "" : "s"} skipped)`
                : "";
            addToast(`Exported ${exported} track${exported === 1 ? "" : "s"}${skippedMsg}`, "success");
        } catch (err) {
            addToast(`Export failed: ${err}`, "error");
        }
    }

    async function handleExportM3u(playlist: Playlist) {
        try {
            addToast("Exporting…", "info");
            const result = await exportPlaylistM3u(playlist.id, playlist.name);
            if (!result) return; // user cancelled
            addToast(`Exported ${result.track_count} track${result.track_count === 1 ? "" : "s"}`, "success");
        } catch (err) {
            addToast(`Export failed: ${err}`, "error");
        }
    }

    async function handleExportFolder(playlist: Playlist) {
        try {
            addToast("Exporting…", "info");
            const result = await exportPlaylistFolder(playlist.id);
            if (!result) return; // user cancelled
            const exported = result.trackCount - result.skippedCount;
            const skippedMsg = result.skippedCount > 0
                ? ` (${result.skippedCount} streaming-only track${result.skippedCount === 1 ? "" : "s"} skipped)`
                : "";
            addToast(`Exported ${exported} track${exported === 1 ? "" : "s"} to ${result.destDir}${skippedMsg}`, "success");
        } catch (err) {
            addToast(`Export failed: ${err}`, "error");
        }
    }

    // Cover helpers
    function initialsFromName(name: string): string {
        if (!name) return "PL";
        const parts = name.trim().split(/\s+/);
        return (
            parts
                .slice(0, 2)
                .map((p) => p[0]?.toUpperCase() ?? "")
                .join("") || name.slice(0, 2).toUpperCase()
        );
    }

    function hashToColor(str: string): string {
        let h = 0;
        for (let i = 0; i < str.length; i++)
            h = (h << 5) - h + str.charCodeAt(i);
        return `hsl(${Math.abs(h) % 360} 30% 30%)`;
    }

    function generateSvgCover(name: string, size = 512): string {
        const initials = initialsFromName(name);
        const bg = hashToColor(name || "playlist");
        const svg =
            `<svg xmlns='http://www.w3.org/2000/svg' width='${size}' height='${size}' viewBox='0 0 ${size} ${size}'>` +
            `<rect width='100%' height='100%' fill='${bg}'/>` +
            `<text x='50%' y='50%' dominant-baseline='middle' text-anchor='middle' font-family='Inter, system-ui, sans-serif' font-size='${Math.floor(size / 3)}' fill='white' font-weight='700'>${initials}</text>` +
            `</svg>`;
        return `data:image/svg+xml;base64,${btoa(unescape(encodeURIComponent(svg)))}`;
    }

    function getCoverSrc(playlist: Playlist): string {
        return (
            $typedPlaylistCovers?.[playlist.id] ??
            playlist.cover_url ??
            generateSvgCover(playlist.name || "Playlist", 512)
        );
    }

    // Handle image error - fallback to generated cover
    function handleImageError(e: Event, playlist: Playlist) {
        const img = e.target as HTMLImageElement;
        img.src = generateSvgCover(playlist.name || "Playlist", 512);
    }

    // Create playlist form
    let newPlaylistName = "";
    let isCreating = false;
    let showCreateForm = false;

    async function handleCreatePlaylist() {
        if (!newPlaylistName.trim()) return;

        isCreating = true;
        try {
            await createPlaylist(newPlaylistName.trim());
            await loadPlaylists();
            newPlaylistName = "";
            showCreateForm = false;
        } catch (err) {
            console.error("Failed to create playlist:", err);
        } finally {
            isCreating = false;
        }
    }

    function handleCreateKeyDown(e: KeyboardEvent) {
        if (e.key === "Enter") {
            handleCreatePlaylist();
        } else if (e.key === "Escape") {
            showCreateForm = false;
            newPlaylistName = "";
        }
    }

    // Import menu (Folder / Zip / M3U)
    let importMenuOpen = false;
    let importMenuTriggerEl: HTMLButtonElement;
    let isImporting = false;

    function toggleImportMenu() {
        importMenuOpen = !importMenuOpen;
    }

    function closeImportMenu() {
        if (!importMenuOpen) return;
        importMenuOpen = false;
        importMenuTriggerEl?.focus();
    }

    function handleImportMenuKeydown(e: KeyboardEvent) {
        if (!importMenuOpen) return;
        if (e.key === "Escape") {
            closeImportMenu();
        }
    }

    async function handleImportFolder() {
        closeImportMenu();
        if (isImporting) return;
        try {
            const path = await pickFolder();
            if (!path) return;

            // if this folder was produced by our own "Export as Folder" (i.e. it has
            // a bundled playlist.m3u8 sitting directly inside it), import it via the
            // same fast, ordered/tagged path as a direct M3U import instead of the
            // generic recursive folder scan below.
            isImporting = true;
            const folderResult = await importPlaylistFolder(path);
            isImporting = false;

            if (folderResult.matched) {
                await loadPlaylists();
                const parts: string[] = [];
                if (folderResult.addedCount) parts.push(`${folderResult.addedCount} added`);
                if (folderResult.matchedCount) parts.push(`${folderResult.matchedCount} already in library`);
                if (folderResult.skippedCount) parts.push(`${folderResult.skippedCount} not found`);
                if (folderResult.failedCount) parts.push(`${folderResult.failedCount} failed`);
                const detail = parts.length ? ` (${parts.join(", ")})` : "";
                addToast(`Imported ${folderResult.trackCount} track${folderResult.trackCount === 1 ? "" : "s"}${detail}`, "success");
                return;
            }

            // no bundled m3u — fall back to the generic recursive folder scan
            // 1. Register listeners before the backend can fire events
            await progressiveScan.prepareImport();

            // 2. invoke the backend
            const playlistId = await beginFolderImport(path);

            // 3. playlist ID into store state (listeners already live)
            await progressiveScan.startImport(playlistId);

            // Wait for scan to finish, with a timeout in case the
            // complete event is never received (e.g. backend crash, reload mid-scan).
            await new Promise<void>((resolve) => {
                const TIMEOUT_MS = 5 * 60 * 1000; // 5 minutes

                const timer = setTimeout(() => {
                    console.warn('[handleImportFolder] Scan completion timed out — forcing resolution');
                    unsub();
                    resolve();
                }, TIMEOUT_MS);

                const unsub = progressiveScan.subscribe(state => {
                    if (!state.isScanning) {
                        clearTimeout(timer);
                        unsub();
                        resolve();
                    }
                });
            });

            await loadPlaylists();
        } catch (err) {
            console.error('Failed to import folder as playlist:', err);
        } finally {
            isImporting = false;
            progressiveScan.reset();
        }
    }

    async function handleImportZip() {
        closeImportMenu();
        if (isImporting) return;
        try {
            const path = await pickFile(["zip"], "Select a playlist ZIP");
            if (!path) return;

            isImporting = true;
            const result = await importPlaylistZip(path);
            await loadPlaylists();

            const parts: string[] = [];
            if (result.addedCount) parts.push(`${result.addedCount} added`);
            if (result.matchedCount) parts.push(`${result.matchedCount} already in library`);
            if (result.skippedCount) parts.push(`${result.skippedCount} streaming-only skipped`);
            if (result.failedCount) parts.push(`${result.failedCount} failed`);
            const detail = parts.length ? ` (${parts.join(", ")})` : "";

            addToast(`Imported ${result.trackCount} track${result.trackCount === 1 ? "" : "s"}${detail}`, "success");
        } catch (err) {
            console.error("Failed to import playlist zip:", err);
            addToast(`Import failed: ${err}`, "error");
        } finally {
            isImporting = false;
        }
    }

    async function handleImportM3u() {
        closeImportMenu();
        if (isImporting) return;
        try {
            const path = await pickFile(["m3u", "m3u8"], "Select an M3U playlist");
            if (!path) return;

            isImporting = true;
            const result = await importPlaylistM3u(path);
            await loadPlaylists();

            const parts: string[] = [];
            if (result.addedCount) parts.push(`${result.addedCount} added`);
            if (result.matchedCount) parts.push(`${result.matchedCount} already in library`);
            if (result.skippedCount) parts.push(`${result.skippedCount} not found`);
            if (result.failedCount) parts.push(`${result.failedCount} failed`);
            const detail = parts.length ? ` (${parts.join(", ")})` : "";

            addToast(`Imported ${result.trackCount} track${result.trackCount === 1 ? "" : "s"}${detail}`, "success");
        } catch (err) {
            console.error("Failed to import playlist m3u:", err);
            addToast(`Import failed: ${err}`, "error");
        } finally {
            isImporting = false;
        }
    }

    // Sorting
    $: sortedPlaylists = [...$playlists].sort((a, b) => {
        const aPinned = isPinned("playlist", a.id, $pinnedItems);
        const bPinned = isPinned("playlist", b.id, $pinnedItems);
        if (aPinned && !bPinned) return -1;
        if (!aPinned && bPinned) return 1;
        return 0;
    });

    const emptyState = {
        icon: `<svg viewBox="0 0 24 24" fill="currentColor"><path d="M15 6H3v2h12V6zm0 4H3v2h12v-2zM3 16h8v-2H3v2zM17 6v8.18c-.31-.11-.65-.18-1-.18-1.66 0-3 1.34-3 3s1.34 3 3 3 3-1.34 3-3V8h3V6h-5z"/></svg>`,
        title: "No playlists yet",
        description: "Create your first playlist to organize your music",
    };
</script>

<div class="playlist-view">
    <header class="view-header">
        <h1>Playlists</h1>
        <div class="header-actions">
            <div class="menu-wrapper" role="presentation" on:keydown={handleImportMenuKeydown}>
                <button
                    class="btn-secondary"
                    on:click={toggleImportMenu}
                    bind:this={importMenuTriggerEl}
                    aria-haspopup="menu"
                    aria-expanded={importMenuOpen}
                    disabled={isImporting}
                >
                    <svg viewBox="0 0 24 24" fill="currentColor" width="20" height="20" aria-hidden="true">
                        <path d="M10 4H4c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V8c0-1.1-.9-2-2-2h-8l-2-2z"/>
                    </svg>
                    {isImporting ? "Importing…" : "Import"}
                    <svg class="chevron" viewBox="0 0 24 24" fill="currentColor" width="16" height="16" aria-hidden="true">
                        <path d="M7 10l5 5 5-5z"/>
                    </svg>
                </button>

                {#if importMenuOpen}
                    <div class="menu-backdrop" role="presentation" on:click={closeImportMenu}></div>
                    <div class="dropdown-menu" role="menu">
                        <button class="dropdown-item" role="menuitem" on:click={handleImportFolder}>
                            <svg viewBox="0 0 24 24" fill="currentColor" width="16" height="16" aria-hidden="true">
                                <path d="M10 4H4c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V8c0-1.1-.9-2-2-2h-8l-2-2z"/>
                            </svg>
                            Folder
                        </button>
                        <button class="dropdown-item" role="menuitem" on:click={handleImportZip}>
                            <svg viewBox="0 0 24 24" fill="currentColor" width="16" height="16" aria-hidden="true">
                                <path d="M20 6h-2.18c.07-.44.18-.88.18-1a3 3 0 0 0-6 0c0 .12.11.56.18 1H10V4c0-1.1-.9-2-2-2H4c-1.1 0-2 .9-2 2v16c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V8c0-1.1-.9-2-2-2zm-8-1c.55 0 1 .45 1 1s-.45 1-1 1-1-.45-1-1 .45-1 1-1zm8 15H4V8h16v12z"/>
                            </svg>
                            ZIP
                        </button>
                        <button class="dropdown-item" role="menuitem" on:click={handleImportM3u}>
                            <svg viewBox="0 0 24 24" fill="currentColor" width="16" height="16" aria-hidden="true">
                                <path d="M15 6H3v2h12V6zm0 4H3v2h12v-2zM3 16h8v-2H3v2zM17 6v8.18c-.31-.11-.65-.18-1-.18-1.66 0-3 1.34-3 3s1.34 3 3 3 3-1.34 3-3V8h3V6h-5z"/>
                            </svg>
                            M3U
                        </button>
                    </div>
                {/if}
            </div>
            <button
            class="btn-secondary"
            on:click={() => (showCreateForm = !showCreateForm)}
            aria-expanded={showCreateForm}
            aria-controls="create-form"
        >
            <svg
                viewBox="0 0 24 24"
                fill="currentColor"
                width="20"
                height="20"
                aria-hidden="true"
            >
                <path d="M19 13h-6v6h-2v-6H5v-2h6V5h2v6h6v2z" />
            </svg>
            New Playlist
        </button>
        </div>
    </header>

    {#if showCreateForm}
        <div
            class="create-form animate-slide-up"
            id="create-form"
            role="form"
            aria-label="Create new playlist"
        >
            <input
                type="text"
                bind:value={newPlaylistName}
                on:keydown={handleCreateKeyDown}
                placeholder="Playlist name..."
                aria-label="Playlist name"
            />
            <button
                class="btn-primary"
                on:click={handleCreatePlaylist}
                disabled={isCreating || !newPlaylistName.trim()}
            >
                {isCreating ? "Creating..." : "Create"}
            </button>
            <button
                class="btn-secondary"
                on:click={() => {
                    showCreateForm = false;
                    newPlaylistName = "";
                }}
            >
                Cancel
            </button>
        </div>
    {/if}

    {#if renamingPlaylist}
        <div
            class="create-form animate-slide-up"
            role="form"
            aria-label="Rename playlist"
        >
            <span class="rename-label">Renaming "{renamingPlaylist.name}"</span>
            <input
                type="text"
                bind:value={renameValue}
                on:keydown={handleRenameKeyDown}
                placeholder="New name..."
                aria-label="New playlist name"
            />
            <button
                class="btn-primary"
                on:click={commitRename}
                disabled={isRenaming || !renameValue.trim()}
            >
                {isRenaming ? "Saving..." : "Rename"}
            </button>
            <button class="btn-secondary" on:click={cancelRename}>Cancel</button
            >
        </div>
    {/if}

    <VirtualizedGrid
        items={sortedPlaylists}
        bind:currentScrollTop
        initialScrollTop={currentScrollTop}
        onItemClick={handlePlaylistClick}
        onItemContextMenu={handlePlaylistContextMenu}
        emptyStateConfig={emptyState}
        let:item={playlist}
    >
        {@const cover = getCoverSrc(playlist)}
        {@const isNowPlaying = playingPlaylistId === playlist.id && playing}
        {@const isPaused = pausedPlaylistId === playlist.id}

        <MediaCard
            {isNowPlaying}
            {isPaused}
            isPinned={isPinned("playlist", playlist.id, $pinnedItems)}
            playTooltip="Play playlist"
            resumeTooltip="Resume playlist"
            pauseTooltip="Pause"
            ariaLabel={playlist.name}
            primaryText={playlist.name}
            secondaryText="Playlist"
            on:play={() => handlePlayPlaylist(playlist.id)}
            on:pause={togglePlay}
        >
            <svelte:fragment slot="cover">
                <img
                    src={cover}
                    alt={playlist.name}
                    loading="lazy"
                    decoding="async"
                    on:error={(e) => handleImageError(e, playlist)}
                />
            </svelte:fragment>
        </MediaCard>
    </VirtualizedGrid>
</div>

<style>
    .playlist-view {
        display: flex;
        flex-direction: column;
        height: 100%;
        padding: var(--spacing-md);
        padding-bottom: 0;
    }

    .view-header {
        display: flex;
        align-items: center;
        justify-content: space-between;
        margin-bottom: var(--spacing-lg);
        flex-shrink: 0;
    }

    .view-header h1 {
        font-size: 2rem;
        font-weight: var(--font-weight-bold);
    }

    .header-actions {
        display: flex;
        align-items: center;
        gap: var(--spacing-sm);
    }

    .menu-wrapper {
        position: relative;
    }

    .chevron {
        margin-left: -4px;
        opacity: 0.7;
    }

    .menu-backdrop {
        position: fixed;
        inset: 0;
        z-index: 20;
    }

    .dropdown-menu {
        position: absolute;
        top: calc(100% + 6px);
        left: 0;
        z-index: 30;
        min-width: 160px;
        background-color: var(--bg-surface);
        border: 1px solid var(--border-color);
        border-radius: var(--radius-md);
        box-shadow: var(--shadow-lg);
        padding: var(--spacing-xs) 0;
        display: flex;
        flex-direction: column;
    }

    .dropdown-item {
        display: flex;
        align-items: center;
        gap: var(--spacing-sm);
        padding: var(--spacing-sm) var(--spacing-md);
        font-size: 0.9rem;
        color: var(--text-secondary);
        background: none;
        border: none;
        text-align: left;
        cursor: pointer;
        transition: background-color var(--transition-fast), color var(--transition-fast);
        width: 100%;
    }

    .dropdown-item:hover {
        background-color: var(--bg-elevated);
        color: var(--text-primary);
    }

    .create-form {
        display: flex;
        align-items: center;
        gap: var(--spacing-sm);
        margin-bottom: var(--spacing-lg);
        padding: var(--spacing-md);
        background-color: var(--bg-elevated);
        border-radius: var(--radius-md);
        flex-shrink: 0;
    }

    .create-form input {
        flex: 1;
        padding: var(--spacing-sm) var(--spacing-md);
        background-color: var(--bg-surface);
        border-radius: var(--radius-sm);
        border: 1px solid var(--border-color);
        color: var(--text-primary);
    }

    .create-form input:focus {
        outline: none;
        border-color: var(--accent-primary);
    }

    .rename-label {
        font-size: var(--font-size-base);
        color: var(--text-secondary);
        white-space: nowrap;
        flex-shrink: 0;
    }

    @media (max-width: 768px) {
        .playlist-view {
        }

        .rename-label {
            display: none;
        }
    }
</style>
