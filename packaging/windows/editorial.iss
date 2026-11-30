// 瑞士排版向导。保留 Inno 的导航、取消确认和安装状态，只改变呈现。
const
  Paper = $F8FAFC;
  Ink = $161413;
  Vermilion = $1722C8;
  ButtonClick = $00F5;

var
  BeginButton: TBitmapButton;
  Percentage: TNewStaticText;
  Track, Fill: TPanel;
  NativeCancelLeft: Integer;

function Rule(Host: TWinControl; X, Y, W, H: Integer; Shade: TColor): TPanel;
begin
  Result := TPanel.Create(WizardForm);
  Result.Parent := Host;
  Result.BevelOuter := bvNone;
  Result.ParentBackground := False;
  Result.Color := Shade;
  Result.SetBounds(X, Y, W, H);
end;

function TextAt(Host: TWinControl; X, Y, Size: Integer; Value, Typeface: String;
  Bold: Boolean): TNewStaticText;
begin
  Result := TNewStaticText.Create(WizardForm);
  Result.Parent := Host;
  Result.Font.Name := Typeface;
  Result.Font.Size := Size;
  if Bold then Result.Font.Style := [fsBold];
  Result.Font.Color := Ink;
  Result.Color := Paper;
  Result.Caption := Value;
  Result.Left := X;
  Result.Top := Y;
end;

procedure ForwardAction(Sender: TObject);
var
  Original: TNewButton;
begin
  if Sender = BeginButton then Original := WizardForm.NextButton
  else Original := WizardForm.CancelButton;
  // 让原生按钮处理导航和取消确认；BM_CLICK 同样适用于键盘激活。
  SendMessage(Original.Handle, ButtonClick, 0, 0);
end;

function Action(Host: TWinControl; X, Y, W: Integer; Value: String;
  Primary: Boolean): TBitmapButton;
var
  Bmp: TBitmap;
  Surface, Foreground: TColor;
begin
  if Primary then begin Surface := Vermilion; Foreground := clWhite; end
  else begin Surface := Paper; Foreground := Ink; end;
  Result := TBitmapButton.Create(WizardForm);
  Result.Parent := Host;
  Result.AutoSize := False;
  Result.SetBounds(X, Y, W, ScaleY(38));
  Result.Caption := Value;
  Result.BackColor := Surface;
  Result.Cursor := crHand;
  Result.OnClick := @ForwardAction;
  Bmp := Result.Bitmap;
  Bmp.Width := W - ScaleX(4);
  Bmp.Height := Result.Height - ScaleY(4);
  Bmp.Canvas.Brush.Color := Surface;
  if Primary then Bmp.Canvas.Pen.Color := Surface else Bmp.Canvas.Pen.Color := Ink;
  Bmp.Canvas.Rectangle(0, 0, Bmp.Width, Bmp.Height);
  Bmp.Canvas.Font.Assign(WizardForm.Font);
  Bmp.Canvas.Font.Size := 12;
  Bmp.Canvas.Font.Color := Foreground;
  Bmp.Canvas.TextOut(ScaleX(12), (Bmp.Height - Bmp.Canvas.TextHeight(Value)) div 2, Value);
  Result.Center := True;
end;

#include "window.iss"

procedure InitializeWizard;
var
  Page: TNewNotebookPage;
  Margin, Split, RightX, ButtonWidth, Mid, W: Integer;
begin
  if not WizardSilent then BuildWindowBar;
  Page := WizardForm.WelcomePage;
  Margin := ScaleX(24);
  W := Page.ClientWidth;
  Split := W * 55 div 100;
  RightX := Split + Margin;
  ButtonWidth := W - RightX - Margin;
  Mid := Page.ClientHeight div 2;
  Page.Color := Paper;
  WizardForm.Color := Paper;
  WizardForm.WizardBitmapImage.Hide;
  WizardForm.WelcomeLabel1.Hide;
  WizardForm.WelcomeLabel2.Hide;
  TextAt(Page, Margin, Mid - ScaleY(88), 59, 'Real', 'Arial', True);
  TextAt(Page, Margin, Mid - ScaleY(10), 59, 'Model', 'Arial', True);
  Rule(Page, Split, ScaleY(24), ScaleX(1), Page.ClientHeight - ScaleY(48), Ink);
  TextAt(Page, RightX, Mid - ScaleY(90), 21, '安装 RealModel', 'Microsoft YaHei UI', True);
  TextAt(Page, RightX, Mid - ScaleY(44), 11, '模型行为对比工具', 'Microsoft YaHei UI', False);
  BeginButton := Action(Page, RightX, Mid + ScaleY(8), ButtonWidth, '下一步', True);
  Action(Page, RightX, Mid + ScaleY(55), ButtonWidth, '取消', False);

  Page := WizardForm.InstallingPage;
  Page.Color := Paper;
  W := Page.ClientWidth;
  TextAt(Page, 0, ScaleY(12), 28, '正在安装', 'Microsoft YaHei UI', True);
  WizardForm.StatusLabel.Top := ScaleY(84);
  WizardForm.FilenameLabel.Top := ScaleY(112);
  WizardForm.ProgressGauge.Hide;
  Track := Rule(Page, 0, ScaleY(170), W - ScaleX(135), ScaleY(18), $D7D8DA);
  Fill := Rule(Track, 0, 0, 0, Track.Height, Vermilion);
  Percentage := TextAt(Page, Track.Width + ScaleX(12), Track.Top - ScaleY(18),
    28, '0%', 'Arial', True);
  WizardForm.WizardSmallBitmapImage.Hide;
  Page := WizardForm.FinishedPage;
  Page.Color := Paper;
  WizardForm.WizardBitmapImage2.Hide;
  TextAt(Page, Margin, ScaleY(45), 48, 'RealModel', 'Arial', True);
  Rule(Page, Margin, ScaleY(143), Page.ClientWidth - 2 * Margin, ScaleY(2), Vermilion);
  WizardForm.FinishedHeadingLabel.SetBounds(Margin, ScaleY(165), W, ScaleY(45));
  WizardForm.FinishedHeadingLabel.Font.Size := 17;
  WizardForm.FinishedLabel.SetBounds(Margin, ScaleY(220), W, ScaleY(60));
  if not WizardSilent then begin
    NativeCancelLeft := WizardForm.CancelButton.Left;
    DragCallback := CreateCallback(@DragMessage);
    EnableDragging(WizardForm);
  end;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  WizardForm.Bevel.Visible := CurPageID <> wpWelcome;
  if not WizardSilent then begin
    WizardForm.CancelButton.Left := NativeCancelLeft;
    WizardForm.CancelButton.TabStop := CurPageID <> wpWelcome;
    CloseAction.Enabled := WizardForm.CancelButton.CanFocus or (CurPageID = wpFinished);
  end;
  if (CurPageID = wpWelcome) and not WizardSilent then begin
    WizardForm.NextButton.Hide;
    // Inno 用原生取消按钮的 CanFocus 决定能否退出，保留它的状态和快捷键。
    WizardForm.CancelButton.Left := -WizardForm.CancelButton.Width;
    if BeginButton.CanFocus then WizardForm.ActiveControl := BeginButton;
  end;
  if CurPageID = wpInstalling then begin
    WizardForm.MainPanel.Hide;
    WizardForm.InnerPage.Color := Paper;
    WizardForm.InnerNotebook.Top := ScaleY(36);
  end;
end;

procedure CurInstallProgressChanged(CurProgress, MaxProgress: Integer);
var
  Pct: Integer;
begin
  if MaxProgress <= 0 then Exit;
  Pct := Round(100.0 * CurProgress / MaxProgress);
  Fill.Width := Track.Width * Pct div 100;
  Percentage.Caption := IntToStr(Pct) + '%';
end;
