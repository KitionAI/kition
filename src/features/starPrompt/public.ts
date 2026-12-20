/**
 * Public entry of the GitHub star prompt for other features: the card the shell mounts, and
 * Settings › About's "Star on GitHub". Import from here, never from internal modules (enforced by
 * tooling/dependency-cruiser.cjs).
 */
export { StarPrompt } from './StarPrompt'
export { starKitionOnGitHub, useStarredOnGitHub } from './starPromptActions'
