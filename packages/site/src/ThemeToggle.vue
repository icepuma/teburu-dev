<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { Moon, Sun } from '@lucide/vue'

const dark = ref(false)
let systemTheme: MediaQueryList | undefined

function syncTheme() {
    const mode = document.documentElement.style.colorScheme
    dark.value = mode ? mode === 'dark' : (systemTheme?.matches ?? false)
}

function toggleTheme() {
    const mode = dark.value ? 'light' : 'dark'
    document.documentElement.style.colorScheme = mode
    syncTheme()
    try {
        localStorage.setItem('teburu-theme', mode)
    } catch {
        // The page can still switch theme when storage is unavailable.
    }
}

onMounted(() => {
    systemTheme = window.matchMedia('(prefers-color-scheme: dark)')
    syncTheme()
    systemTheme.addEventListener('change', syncTheme)
})

onUnmounted(() => {
    systemTheme?.removeEventListener('change', syncTheme)
})
</script>

<template>
    <button
        type="button"
        class="theme"
        :aria-label="dark ? 'Switch to light mode' : 'Switch to dark mode'"
        :aria-pressed="dark"
        :title="dark ? 'Switch to light mode' : 'Switch to dark mode'"
        @click="toggleTheme"
    >
        <Sun v-if="dark" :size="19" />
        <Moon v-else :size="19" />
    </button>
</template>
