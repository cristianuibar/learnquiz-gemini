import { createInertiaApp } from '@inertiajs/react'
import { useRef, useState, type SubmitEvent } from 'react'
import { createRoot } from 'react-dom/client'
import './app.css'
import book from './book.svg'

type HomeProps = { email: string | null, geminiAvailable: boolean }
type Preview = { title: string, objective: string }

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
      window.location.reload()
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

function Home({ email, geminiAvailable }: HomeProps) {
  const [topic, setTopic] = useState('')
  const [preview, setPreview] = useState<Preview>()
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
    setPreview(undefined)
    try {
      const response = await post('/preview', { topic: topic.trim() })
      setPreview(await response.json())
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Please try again.')
    } finally {
      setBusy(false)
    }
  }

  return <>
    <header className="mx-auto flex max-w-7xl flex-wrap items-center justify-between gap-4 px-5 py-6 sm:px-10">
      <div className="flex items-center gap-2 text-xl font-bold tracking-tight">
        <svg width="30" height="30" viewBox="0 0 30 30" aria-hidden="true" fill="var(--violet)">
          <path d="M1 4q8 0 13 5v18Q9 22 1 22zm28 0q-8 0-13 5v18q5-5 13-5z"/>
        </svg>
        LearnQuiz Gemini
      </div>
      <Account email={email} />
    </header>
    <main className="mx-auto max-w-3xl px-5 pt-[8vh] pb-12 text-center">
      <img className="mx-auto mb-7 w-48 sm:w-60" src={book} alt="" />
      <h1>What do you want<br /> to <em>learn?</em></h1>
      <form className="topic mx-auto mt-10 flex max-w-xl flex-col gap-2 sm:flex-row" onSubmit={submit}>
        <input aria-label="Topic" required placeholder="Enter a topic" value={topic}
          disabled={!geminiAvailable || busy}
          onChange={event => {
            setTopic(event.target.value)
            setPreview(undefined)
            setError('')
          }} />
        <button className="primary shrink-0" disabled={!geminiAvailable || busy || !topic.trim()}>
          {busy ? 'Preparing…' : 'Preview lesson'}
        </button>
      </form>
      {!geminiAvailable && <p className="mt-4">Lesson previews are offline. Gemini isn’t configured.</p>}
      {error && <p className="mt-4" role="alert">{error}</p>}
      <div aria-live="polite">
        {preview && <article className="mx-auto mt-8 max-w-xl text-left wrap-anywhere">
          <h2>{preview.title}</h2>
          <p className="mt-2 text-lg">{preview.objective}</p>
        </article>}
      </div>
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
