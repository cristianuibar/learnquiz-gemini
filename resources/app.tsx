import { createInertiaApp } from '@inertiajs/react'
import { useRef, useState, type SubmitEvent } from 'react'
import { createRoot } from 'react-dom/client'
import './app.css'
import book from './book.svg'

type SavedPath = { id: string, topic: string }
type HomeProps = {
  email: string | null
  geminiAvailable: boolean
  nextReview: { id: string, prompt: string } | null
  paths: SavedPath[]
  path: SavedPath & { lessons: { title: string, objective: string }[] } | null
}

async function post(path: string, data: Record<string, string>) {
  const response = await fetch(path, {
    method: 'POST',
    mode: 'same-origin',
    headers: { 'Content-Type': 'application/json', 'X-LearnQuiz': '1' },
    body: JSON.stringify(data),
  })
  if (!response.ok) {
    const body = await response.json().catch(() => null)
    throw new Error(body?.error || 'Request failed. Please try again.')
  }
  return response
}

function Account({ email }: Pick<HomeProps, 'email'>) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [register, setRegister] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const action = register ? 'Create account' : 'Log in'

  async function authenticate(path: string, data: Record<string, string>) {
    setBusy(true)
    setError('')
    try {
      await post(path, data)
      if (path === '/register') window.location.reload()
      else window.location.assign('/')
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Please try again.')
      setBusy(false)
    }
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault()
    const fields = new FormData(event.currentTarget)
    const password = String(fields.get('password'))
    const length = new TextEncoder().encode(password).length
    if (length < 10 || length > 72) {
      setError('Use a password of 10–72 bytes. Some characters use more than one byte.')
      return
    }
    authenticate(register ? '/register' : '/login', { email: String(fields.get('email')).trim(), password })
  }

  if (email) {
    return <div className="flex min-w-0 items-center gap-3">
      <span className="truncate text-sm">{email}</span>
      <button className="secondary shrink-0" disabled={busy} onClick={() => authenticate('/logout', {})}>Log out</button>
      {error && <p role="alert">{error}</p>}
    </div>
  }

  function open(create: boolean) {
    setRegister(create)
    setError('')
    dialog.current?.showModal()
  }

  return <>
    <div className="flex items-center gap-3 sm:gap-6">
      <button onClick={() => open(false)}>Log in</button>
      <button className="secondary" onClick={() => open(true)}>Create account</button>
    </div>
    <dialog ref={dialog} aria-labelledby="account-title" onCancel={event => {
      if (busy) event.preventDefault()
    }} onClose={event => event.currentTarget.querySelector('form')?.reset()}>
      <form className="grid gap-5" onSubmit={submit}>
        <div className="flex items-center justify-between">
          <h2 id="account-title">{action}</h2>
          <button type="button" aria-label="Close" disabled={busy} className="size-10 text-2xl"
            onClick={() => dialog.current?.close()}>×</button>
        </div>
        <label>Email
          <input type="email" name="email" required autoComplete="username" autoFocus />
        </label>
        <label>Password
          <input type="password" name="password" required autoComplete={register ? 'new-password' : 'current-password'} />
        </label>
        {error && <p role="alert">{error}</p>}
        <button className="primary" disabled={busy}>{busy ? 'Please wait…' : action}</button>
      </form>
    </dialog>
  </>
}

function NewPath({ geminiAvailable }: Pick<HomeProps, 'geminiAvailable'>) {
  const [topic, setTopic] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  async function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault()
    if ([...topic.trim()].length > 200) {
      setError('Use 200 characters or fewer for your topic.')
      return
    }
    setBusy(true)
    setError('')
    try {
      const response = await post('/paths', { topic: topic.trim() })
      const { id } = await response.json()
      window.location.assign(`/paths/${id}`)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Please try again.')
      setBusy(false)
    }
  }

  return <>
    <img className="mx-auto mb-7 w-48 sm:w-60" src={book} alt="" />
    <h1>What do you want<br /> to <em>learn?</em></h1>
    <form className="topic mx-auto mt-10 flex max-w-xl flex-col gap-2 sm:flex-row" onSubmit={submit}>
      <input aria-label="Topic" required placeholder="Enter a topic" value={topic}
        disabled={!geminiAvailable || busy}
        onChange={event => {
          setTopic(event.target.value)
          setError('')
        }} />
      <button className="primary shrink-0" disabled={!geminiAvailable || busy || !topic.trim()}>
        {busy ? 'Creating…' : error ? 'Try again' : 'Create path'}
      </button>
    </form>
    {!geminiAvailable && <p className="mt-4">Creating new paths is currently unavailable.</p>}
    {error && <p className="mt-4" role="alert">{error}</p>}
  </>
}

function Home({ email, geminiAvailable, nextReview, paths, path }: HomeProps) {
  return <>
    <header className="mx-auto flex max-w-7xl flex-wrap items-center justify-between gap-4 px-5 py-6 sm:px-10">
      <a href="/" className="flex items-center gap-2 text-xl font-bold tracking-tight">
        <svg width="30" height="30" viewBox="0 0 30 30" aria-hidden="true" fill="var(--violet)">
          <path d="M1 4q8 0 13 5v18Q9 22 1 22zm28 0q-8 0-13 5v18q5-5 13-5z"/>
        </svg>
        LearnQuiz Gemini
      </a>
      <Account email={email} />
    </header>
    <main className="mx-auto max-w-3xl px-5 pt-[8vh] pb-12 text-center wrap-anywhere">
      {path ? <article className="mx-auto max-w-xl text-left">
        <a href="/" className="font-semibold text-(--violet) hover:underline">← New topic</a>
        <h1 className="mt-6 text-4xl! sm:text-6xl!">{path.topic}</h1>
        <ol className="mt-10 list-decimal space-y-8 pl-10 marker:font-bold marker:text-(--violet)">
          {path.lessons.map((lesson, index) => <li key={index} className="pl-2">
            <h2>{lesson.title}</h2>
            <p className="mt-2 text-lg">{lesson.objective}</p>
          </li>)}
        </ol>
      </article> : <NewPath geminiAvailable={geminiAvailable} />}
      {!path && <section aria-labelledby="review" className="mx-auto mt-12 max-w-xl text-left">
        <h2 id="review">Next review</h2>
        <p className="mt-4 whitespace-pre-wrap">{nextReview?.prompt ?? 'No reviews due right now.'}</p>
      </section>}
      {paths.length > 0 && <nav aria-labelledby="saved" className="mx-auto mt-12 max-w-xl text-left">
        <h2 id="saved">Saved paths</h2>
        <ul className="mt-4 divide-y divide-[#ded9e8]">
          {paths.map(saved => <li key={saved.id}>
            <a href={`/paths/${saved.id}`} aria-current={path?.id === saved.id ? 'page' : undefined}
              className="block py-3 font-semibold text-(--violet) hover:underline aria-[current=page]:underline">
              {saved.topic}
            </a>
          </li>)}
        </ul>
      </nav>}
    </main>
  </>
}

createInertiaApp({
  resolve: () => Home,
  progress: false,
  setup({ el, App, props }) {
    createRoot(el).render(<App {...props} />)
  },
})
