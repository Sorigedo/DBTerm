import ToolDirectory from './ToolDirectory'
import './tools-layout.css'

export default function ToolsHome() {
  return (
    <div className="tools-home">
      <div className="tools-home__header">
        <div>
          <h1>工具中心</h1>
          <p>常用开发与运维小工具</p>
        </div>
      </div>

      <ToolDirectory gridClassName="tools-grid" />
    </div>
  )
}
