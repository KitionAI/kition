# The windows of Setup and the uninstaller, and their buttons.
Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class Screen {
  delegate bool Each(IntPtr window, IntPtr data);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each each, IntPtr data);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, Each each, IntPtr data);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
  [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr window);
  [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr window, int id);
  [DllImport("user32.dll")] public static extern IntPtr GetShellWindow();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr window, StringBuilder text, int size);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr window, StringBuilder text, int size);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string kind, string text);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr window, uint message, IntPtr one, IntPtr two);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr SendMessage(IntPtr window, uint message, IntPtr one, StringBuilder two);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr SendMessage(IntPtr window, uint message, IntPtr one, string two);

  static string Of(IntPtr window, bool kind) {
    var text = new StringBuilder(512);
    if (kind) GetClassName(window, text, 512); else GetWindowText(window, text, 512);
    return text.ToString();
  }
  static IntPtr Dialog(bool pages) {
    var found = IntPtr.Zero;
    EnumWindows((window, _) => {
      if (!IsWindowVisible(window) || Of(window, true) != "#32770" || !Of(window, false).StartsWith("Kition")) return true;
      if ((GetDlgItem(window, 1028) != IntPtr.Zero) != pages) return true;
      found = window;
      return false;
    }, IntPtr.Zero);
    return found;
  }
  // The window with the pages, and the message over it.
  public static IntPtr Pages() { return Dialog(true); }
  public static IntPtr Message() { return Dialog(false); }
  public static IntPtr Page() { return Pages() == IntPtr.Zero ? IntPtr.Zero : FindWindowEx(Pages(), IntPtr.Zero, "#32770", null); }
  public static string Words(IntPtr dialog) {
    var words = new List<string>();
    EnumChildWindows(dialog, (window, _) => {
      var text = new StringBuilder(2048);
      SendMessage(window, 0x000D, (IntPtr)2048, text);
      if (text.Length > 0) words.Add(text.ToString());
      return true;
    }, IntPtr.Zero);
    return string.Join(" | ", words);
  }
  static IntPtr FolderBox() { return Page() == IntPtr.Zero ? IntPtr.Zero : GetDlgItem(Page(), 1019); }
  public static string Folder() {
    if (FolderBox() == IntPtr.Zero) return "";
    var text = new StringBuilder(512);
    SendMessage(FolderBox(), 0x000D, (IntPtr)512, text);
    return text.ToString();
  }
  public static void Choose(string folder) { SendMessage(FolderBox(), 0x000C, IntPtr.Zero, folder); }
  public static bool CanGoOn() { return IsWindowEnabled(GetDlgItem(Pages(), 1)); }
  public static void GoOn() { PostMessage(Pages(), 0x0111, (IntPtr)1, GetDlgItem(Pages(), 1)); }
  public static void Close(IntPtr window) { PostMessage(window, 0x0010, IntPtr.Zero, IntPtr.Zero); }
  public static void Agree(IntPtr message) { PostMessage(message, 0x0111, (IntPtr)1, GetDlgItem(message, 1)); }
}
'@
