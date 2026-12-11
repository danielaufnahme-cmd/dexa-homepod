// The tab bar scrolls sideways (25+ tabs, no scrollbar): keep the selected tab in view, also when a
// tab is opened from a link or #hash.
{
  const baseShowTab = showTab;
  showTab = function (name) {
    baseShowTab(name);
    const b = document.querySelector('nav button[aria-selected="true"]');
    if (b) b.scrollIntoView({ inline: 'center', block: 'nearest' });
  };
}
