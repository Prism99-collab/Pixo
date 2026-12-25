# Control your PC from your phone

Open **Phone → Remote control** in Pixo. The original Phone QR is for files and text. Use **Show QR** inside Remote for desktop control.

Pixo selects Tailscale when the host has a working Tailscale link. If only LAN is available, Pixo selects **LAN / VPN**. It never turns on LAN sharing automatically. To reconnect Tailscale, choose its tab and select **Open Tailscale**. Check that both devices are online, then refresh.

## Set up Tailscale

1. In **Phone → Remote control → Tailscale**, choose **Get TailRemote** and **Get Tailscale**. Each button downloads the Windows installer directly. Run the installers, then open both apps. If you already have them, use the **Open** buttons.
2. On your phone, install [Tailscale](https://tailscale.com/download) for Android or iOS. You can also scan the **Tailscale for phone** code in **How to use**.
3. Join the same Tailscale network on both devices. Choose Tailscale in TailRemote. If the host requests HTTPS, follow its setup instructions. On a managed network you may need your administrator.
4. Go back to **Remote control**, refresh, select **Tailscale** and tap **Show QR**. Scan with your phone camera. Open the link in your browser to see and control your PC. No separate viewer is required.

## On trusted Wi-Fi

With the host running, connect both devices to the same private Wi-Fi. In **Remote control → Host settings**, enable **LAN / VPN** and confirm. Go back, choose **LAN / VPN**, then **Show LAN QR**. If you have several adapters and the link fails, try **Next address**. Avoid public Wi-Fi and never forward the port to the internet.

## End access

Treat the QR like a password. It hides after 30 seconds. That does not expire the link or disconnect a session. **Disable LAN** turns off local access. **Host settings → New LAN passcode** replaces previous LAN links. To stop the entire host, choose the Tailscale tab, select **Stop host** and confirm. Closing Pixo alone leaves TailRemote running.

For display options, startup and remote unlock, use **Host settings → Open**. Check the [TailRemote guide](https://tailremote.com/docs) for host configuration. The phone is the controller. This feature does not mirror your phone onto Windows.