import { Header } from './components/Header'
import { RecoilRoot } from 'recoil'
import { Main } from './components/Main'
import { SideMenu } from './components/SideMenu'
import { ToastContainer } from 'react-toastify';
import { NoteHotkeys } from './components/NoteHotkeys';
import { NoteControlsProvider } from './hooks/NoteControls';
import 'react-medium-image-zoom/dist/styles.css'

function App() {

  return (
    <RecoilRoot>
      <NoteControlsProvider>
        <NoteHotkeys />
        <Header />
        <div className="flex select-none">
          <SideMenu />
          <Main />
        </div>
        <ToastContainer/>
      </NoteControlsProvider>
    </RecoilRoot>
  )
}

export default App
