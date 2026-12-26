import { SearchIcon as Search } from '@kition/tessera/icons/react'
import { TextInput } from '@kition/tessera/ui'

type KitSearchFieldProps = {
  query: string
  onQueryChange: (query: string) => void
  /** What it finds: its placeholder and name. */
  label: string
  width?: number
  testId: string
}

/** Narrows a list on the Kits page. Escape empties it before it does anything to the page around it. */
export function KitSearchField({ query, onQueryChange, label, width, testId }: KitSearchFieldProps) {
  return (
    <TextInput
      type="search"
      size="sm"
      width={width}
      prefix={<Search className="size-4" aria-hidden="true" />}
      value={query}
      onChange={(event) => onQueryChange(event.target.value)}
      onKeyDown={(event) => {
        if (event.key !== 'Escape' || !query) return
        event.preventDefault()
        onQueryChange('')
      }}
      placeholder={label}
      aria-label={label}
      data-testid={testId}
    />
  )
}
