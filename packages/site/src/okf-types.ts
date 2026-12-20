export type FunctionState =
    | 'supported'
    | 'capability_gated'
    | 'excluded_by_adr'
    | 'conformance_pending'
    | 'not_started'
    | 'implemented'
    | 'pilot'

export interface FunctionEntry {
    name: string
    family: string
    category: string
    description: string
    documentation_url: string
    documentation_note: string | null
    state: FunctionState
    min_args: number | null
    max_args: number | null
    prefix: string | null
    aliases: string[]
    volatile: boolean
    capabilities: string[]
    implementation: string
    module: string | null
    reason: string | null
    adr: string | null
    introduced: string | null
}

export interface FamilyInfo {
    id: string
    title: string
    summary: string
    description: string
    total: number
    counts: Partial<Record<FunctionState, number>>
    concept: string
}

export interface FunctionIndex {
    schema: string
    okf_version: string
    generated_from: {
        inventory: string
        source_title: string
        source_url: string
        source_retrieved: string
        baseline: string
    }
    counts: Record<string, number>
    families: FamilyInfo[]
    functions: FunctionEntry[]
}

export interface OkfFrontmatter {
    type?: string
    title?: string
    description?: string
    tags?: string[]
    status?: string
    license?: string
    okf_version?: string
    generated?: { by?: string; at?: string }
    verified?: Array<{ by?: string; at?: string }> | { by?: string; at?: string }
    [key: string]: unknown
}

export interface OkfConcept {
    id: string
    raw: string
    frontmatter: OkfFrontmatter
    body: string
}

export interface OkfBundle {
    index: OkfConcept
    usage: OkfConcept
    gaps: OkfConcept
    verification: OkfConcept
    families: Record<string, OkfConcept>
    functions: FunctionIndex
    trustTier: 'unverified' | 'machine-confirmed' | 'human-reviewed'
}
