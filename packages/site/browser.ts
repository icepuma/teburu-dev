import { chromium, type Browser } from 'playwright'

export async function launchBrowser(): Promise<Browser> {
    const executablePath = process.env.PLAYWRIGHT_EXECUTABLE
    if (executablePath) {
        return chromium.launch({ executablePath, headless: true })
    }
    try {
        return await chromium.launch({ headless: true })
    } catch {
        const channel = process.env.PLAYWRIGHT_CHANNEL || 'chrome'
        return chromium.launch({ channel, headless: true })
    }
}
