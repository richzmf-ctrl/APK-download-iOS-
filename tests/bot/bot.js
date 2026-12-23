// Joins a server, reports its own position once a second, and leaves after N seconds.
// usage: node bot.js <port> <version> <name> <seconds>
const mineflayer = require('mineflayer')
const [port, version, username, seconds] = process.argv.slice(2)
const bot = mineflayer.createBot({ host: '127.0.0.1', port: +port, version, username, auth: 'offline' })
const say = (type, extra) => console.log(JSON.stringify({ type, ...extra }))
bot.once('spawn', () => {
  say('spawn', {})
  setInterval(() => { const p = bot.entity.position; say('pos', { x: p.x, y: p.y, z: p.z }) }, 1000)
  setTimeout(() => { bot.quit(); setTimeout(() => process.exit(0), 500) }, +seconds * 1000)
})
bot.on('kicked', r => { say('kicked', { reason: String(r) }); process.exit(2) })
bot.on('error', e => { say('error', { message: e.message }); process.exit(3) })
